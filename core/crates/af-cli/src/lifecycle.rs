//! `status`, `continue` and `abort` over started runs (design §6, §5
//! `status_json` 합성, §7.1 claim 투영, §7.2 three axes, §15 실행 kit 고정;
//! §20.2 PR 9).
//!
//! - `status [--run <id> | --worktree int-<run>]`: the install report plus
//!   one projected row per run (recorded facts) and, for the selected run,
//!   `observed_now` (a read-only observation: no record, no claim, no
//!   checkout written) and the v1 `status_json:`/`next_command:` lines.
//!   At the leader with ≥2 active runs nothing is selected: no v1 lines
//!   (D-M12, #136).
//! - `continue [--run <id>] [--worktree int-<run>] [--take-over]
//!   [--approve <token>] [--clear-stale-lock]`: refuses a kit whose version
//!   is not the run's pin (rc 2, nothing written); observes the int ws
//!   (`ws.observed` on change, claim re-created from the ledger), the bundle
//!   copy and the leader (`leader.observed` on change), applies the
//!   requested take-over / approval / stale-lock removal, then `next()`;
//!   every append is under the run lock against the tail it read.
//! - `abort [--run <id>]`: the CLI principal in `run.aborted.authorized_by`;
//!   a damaged ledger is sealed into the state root archive (never edited).
//! - `verify-done [--run <id> | --worktree int-<run>]`: the selected run's
//!   Decision as `{run, verdict, decision, missing}` and an exit code (0 only
//!   for a recorded `run.done`); kit-fixed like `continue`, nothing written.

use std::cell::Cell;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_boundary::repo::Registration;
use af_core::ledger::Record;
use af_core::record::{BundleState, Payload, SubmitScope, UnmeasuredReason, WsKind, WsState};
use af_core::{Blocked, Decision};
use af_install::kitjson::Installed;
use serde_json::{Map, Value, json};

use crate::control;
use crate::gitctl::Ctl;
use crate::observe;
use crate::principal::{self, CallerScope, Principal, ScopeClass};
use crate::project;
use crate::runsel::{self, Implicit, RunView};
use crate::scope::{self, RunScopeLookup};
use crate::store::{AppendError, RunDir, RunLock, RunLockEviction};
use crate::{VERSION, claim, line, start, verify};

type Outcome = Result<(String, u8), (String, u8)>;

// --- selection ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Select {
    pub run: Option<String>,
    pub worktree: Option<String>,
}

pub(crate) struct Where {
    pub(crate) location: af_git::Location,
    pub(crate) leader: PathBuf,
    pub(crate) common: PathBuf,
}

pub(crate) fn here() -> Result<Where, (String, u8)> {
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let location = af_git::locate(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let leader = af_install::target::leader_of(&location.common).ok_or_else(|| {
        (
            format!(
                "{}: unsupported repository layout",
                location.common.display()
            ),
            2,
        )
    })?;
    let leader = std::fs::canonicalize(&leader).unwrap_or(leader);
    Ok(Where {
        common: location.common.clone(),
        leader,
        location,
    })
}

/// The selected run, or `None` (status only: nothing implicit to select).
pub(crate) fn resolve(
    w: &Where,
    views: &[RunView],
    sel: &Select,
    required: bool,
) -> Result<Option<String>, (String, u8)> {
    if let Some(name) = &sel.worktree {
        return runsel::by_worktree(views, name, sel.run.as_deref())
            .map(|view| Some(view.run.clone()))
            .map_err(|message| (message, 2));
    }
    if let Some(run) = &sel.run {
        return Ok(Some(run.clone()));
    }
    match runsel::implicit(views, &w.location.top, w.location.linked) {
        Implicit::One(view) => Ok(Some(view.run.clone())),
        Implicit::None if !required => Ok(None),
        Implicit::None if w.location.linked => Err((
            format!(
                "{} is not the integration workspace of a run; name the run (`--run <id>` from the leader)",
                w.location.top.display()
            ),
            2,
        )),
        Implicit::None => Err((
            "no active run in this repository (start one with `af start`)".to_owned(),
            2,
        )),
        Implicit::Many(_) if !required => Ok(None),
        Implicit::Many(many) => Err((
            format!(
                "{} active runs — name one with --run <id> (or --worktree int-<run>):\n{}",
                many.len(),
                runsel::listing(&many)
            ),
            2,
        )),
    }
}

/// `_foreign_checkout_target` (§6, #370·#371, v2.10.10): inside a linked
/// checkout only the run whose ledger allocates that checkout may be named —
/// a checkout that is no run's ws names none (`status`·`continue`·`abort`).
pub(crate) fn refuse_foreign(w: &Where, views: &[RunView], run: &str) -> Result<(), (String, u8)> {
    if !w.location.linked {
        return Ok(());
    }
    match runsel::by_checkout(views, &w.location.top) {
        Some(owner) if owner.run == run => Ok(()),
        _ => Err((
            format!(
                "run {run} is not the run of this checkout ({}); name it from the leader checkout — nothing was written",
                w.location.top.display()
            ),
            2,
        )),
    }
}

pub(crate) fn open_run(common: &Path, run: &str) -> Result<RunDir, (String, u8)> {
    RunDir::open(common, run).map_err(|e| open_error(common, run, &e))
}

/// Why the run directory did not open: a replaced path component is
/// `runtime_replaced` (abort-only, G44 — rc 1, never followed), an absent
/// one no such run (rc 2).
pub(crate) fn open_error(common: &Path, run: &str, e: &io::Error) -> (String, u8) {
    if let Some(replaced) = af_install::active::replaced(&common.join("agent-flow"), run) {
        return (format!("run {run}: {}", replaced.detail(run)), 1);
    }
    if e.kind() == io::ErrorKind::NotFound {
        return (format!("no such run: {run}"), 2);
    }
    (format!("cannot open run {run}: {e}"), 1)
}

/// Fold a later `advance` into what `continue` already drove: edges add up, and
/// a render (or a blocked render) the later pass produced replaces the earlier
/// one as a pair, so the answer names the last render the run reached. The
/// `leader_ff` observation is not part of this fold (the fan-out loop never
/// produced one; the other call sites merge it themselves).
fn merge_more(driven: &mut crate::interp::Driven, more: crate::interp::Driven) {
    driven.edges += more.edges;
    if more.render.is_some() || more.render_blocked.is_some() {
        driven.render = more.render;
        driven.render_blocked = more.render_blocked;
    }
}

pub(crate) fn ctl(common: &Path) -> Option<Ctl> {
    match af_install::self_installation() {
        Some(Installed::Present(record)) => Ctl::from_record(&record, common),
        Some(_) => None,
        None => {
            let leader =
                af_install::target::leader_of(common).unwrap_or_else(|| common.to_path_buf());
            let layout = af_install::kitjson::Layout::new(&leader, common);
            match af_install::kitjson::read(&layout) {
                Installed::Present(record) => Ctl::from_record(&record, common),
                _ => None,
            }
        }
    }
}

pub(crate) fn pinned_kit(records: &[Record]) -> Option<String> {
    records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => Some(c.kit_version.clone()),
        _ => None,
    })
}

fn bundle_digest(records: &[Record]) -> Option<String> {
    records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b.graph.digest_source.clone()),
        _ => None,
    })
}

fn base_oid(records: &[Record]) -> String {
    records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::RunCreated(c) => Some(c.integration_base_oid.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// The bundle copy against its pin (#224, v2.10.10): `same`, `mismatch`
/// (other bytes, or unreadable) or `missing` (no copy — never "none": the
/// ledger pinned a bundle), with the digest of the bytes found.
fn bundle_now(dir: &RunDir, pinned: &str, records: &[Record]) -> (BundleState, Option<String>) {
    use crate::interp::{prompt_copies_state, skill_copies_state, worse};
    let (state, digest) = composition_now(dir, pinned);
    // v2.10.13: the pinned profile copies are bundle members too (PR 10+ start).
    // v2.10.14 (PR #25 review): so are the attached skills' copies.
    // §33.3 (2026-10-28): and the node prompt copies.
    let state = [
        verify::profile_copies_state(dir, records),
        skill_copies_state(dir, records),
        prompt_copies_state(dir, records),
    ]
    .into_iter()
    .fold(state, worse);
    (state, digest)
}

fn composition_now(dir: &RunDir, pinned: &str) -> (BundleState, Option<String>) {
    match dir.read_in("bundle", "composition.yaml") {
        Ok(Some(bytes)) => {
            let digest = af_core::ledger::sha256_hex(&bytes);
            let state = if digest == pinned {
                BundleState::Same
            } else {
                BundleState::Mismatch
            };
            (state, Some(digest))
        }
        Ok(None) => (BundleState::Missing, None),
        Err(e) => (crate::interp::member_state(Err(e), ""), None),
    }
}

fn bundle_label(dir: &RunDir, records: &[Record]) -> Value {
    match bundle_digest(records) {
        None => json!("none"),
        Some(pinned) => json!(bundle_now(dir, &pinned, records).0),
    }
}

fn latest_ws_state(records: &[Record], ws: &str) -> WsState {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::WsObserved(o) if o.ws == ws => Some(o.state),
            Payload::WsAllocated(a) if a.ws == ws => Some(WsState::Present),
            _ => None,
        })
        .unwrap_or(WsState::Present)
}

enum WorktreeObservationError {
    HistoricalProofMissing,
    RegistrationUnverified,
}

enum WorktreeObservation {
    Exact(Registration),
    LegacyClaim(Registration),
    Replaced(Registration),
    Absent,
}

impl WorktreeObservation {
    fn state_and_record_change(
        &self,
        records: &[Record],
        ws: &str,
    ) -> (WsState, Option<Map<String, Value>>) {
        let (state, reg) = match self {
            Self::Exact(reg) | Self::LegacyClaim(reg) => (WsState::Present, Some(reg)),
            Self::Replaced(reg) => (WsState::Replaced, Some(reg)),
            Self::Absent => (WsState::Absent, None),
        };
        let change = (state != latest_ws_state(records, ws)).then(|| {
            let identity =
                reg.map_or_else(String::new, |r| format!("{}:{}:{}", r.entry, r.dev, r.ino));
            rec(
                "ws.observed",
                json!({"ws": ws, "state": state, "identity": identity}),
                None,
                None,
            )
        });
        (state, change)
    }

    fn recreate_claim(
        &self,
        common: &Path,
        leader: &Path,
        run: &str,
        ws: &str,
        path: &Path,
        seq: u64,
    ) -> Result<bool, (String, u8)> {
        let Self::Exact(reg) = self else {
            return Ok(false);
        };
        if claim::exists(leader, run) {
            return Ok(false);
        }
        if reg.btime_ns.is_none()
            || af_boundary::repo::registration(common, path).as_ref() != Some(reg)
        {
            return Err((
                format!(
                    "run {run}: worktree or claim changed during recovery — retry `af continue --run {run}`"
                ),
                2,
            ));
        }
        let bytes = claim::body(run, ws, path, reg, seq);
        claim::publish(leader, run, &bytes)
            .map_err(|e| (format!("cannot re-create the claim of run {run}: {e}"), 1))?;
        Ok(true)
    }
}

fn observe_worktree(
    common: &Path,
    leader: &Path,
    run: &str,
    path: &Path,
    records: &[Record],
) -> Result<WorktreeObservation, WorktreeObservationError> {
    let Some((seq, allocation)) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::WsAllocated(a) if a.kind == WsKind::Integration => Some((r.seq, a)),
        _ => None,
    }) else {
        return Ok(WorktreeObservation::Absent);
    };
    if Path::new(&allocation.path) != path {
        return Ok(WorktreeObservation::Absent);
    }
    let Some(reg) = af_boundary::repo::registration(common, path) else {
        return match std::fs::symlink_metadata(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(WorktreeObservation::Absent),
            _ => Err(WorktreeObservationError::RegistrationUnverified),
        };
    };
    observe_registered_worktree(run, seq, allocation, reg, || claim::read(leader, run))
}

fn observe_registered_worktree(
    run: &str,
    seq: u64,
    allocation: &af_core::record::WsAllocated,
    reg: Registration,
    read_claim: impl FnOnce() -> Option<Value>,
) -> Result<WorktreeObservation, WorktreeObservationError> {
    if let Some(id) = &allocation.identity {
        if id.entry != reg.entry || id.dev != reg.dev || id.ino != reg.ino {
            return Ok(WorktreeObservation::Replaced(reg));
        }
        if let (Some(expected), Some(actual)) = (id.btime_ns, reg.btime_ns) {
            return Ok(if expected == actual {
                WorktreeObservation::Exact(reg)
            } else {
                WorktreeObservation::Replaced(reg)
            });
        }
    }
    let claim = read_claim().ok_or(WorktreeObservationError::HistoricalProofMissing)?;
    let id = &claim["checkout_identity"];
    if claim["schema"].as_u64() != Some(claim::SCHEMA)
        || claim["run"].as_str() != Some(run)
        || claim["ws"].as_str() != Some(&allocation.ws)
        || claim["ws_allocated_seq"].as_u64() != Some(seq)
        || id["path"].as_str() != Some(&allocation.path)
    {
        return Err(WorktreeObservationError::HistoricalProofMissing);
    }
    let (Some(entry), Some(dev), Some(ino)) =
        (id["entry"].as_str(), id["dev"].as_u64(), id["ino"].as_u64())
    else {
        return Err(WorktreeObservationError::HistoricalProofMissing);
    };
    if entry == reg.entry && dev == reg.dev && ino == reg.ino {
        Ok(WorktreeObservation::LegacyClaim(reg))
    } else if allocation.identity.is_some() {
        Err(WorktreeObservationError::HistoricalProofMissing)
    } else {
        Ok(WorktreeObservation::Replaced(reg))
    }
}

fn observe_continue_worktree(
    common: &Path,
    leader: &Path,
    run: &str,
    path: &Path,
    records: &[Record],
) -> Result<WorktreeObservation, (String, u8)> {
    observe_worktree(common, leader, run, path, records).map_err(|error| {
        let message = match error {
            WorktreeObservationError::HistoricalProofMissing => format!(
                "worktree_identity_unproven: run {run} has a registered integration workspace \
                 at {} but lacks historical registration proof — to keep the checkout, run \
                 `af abort --run {run}` then `af start --reuse-existing-worktree` from that checkout",
                path.display()
            ),
            WorktreeObservationError::RegistrationUnverified => format!(
                "worktree_registration_unverified: cannot verify the integration workspace of run {run} at {} — retry `af continue --run {run}` once the Git registration is available",
                path.display()
            ),
        };
        (message, 2)
    })
}

pub(crate) fn verified_ws_registration(
    common: &Path,
    leader: &Path,
    run: &str,
    path: &Path,
    records: &[Record],
) -> Option<Registration> {
    match observe_worktree(common, leader, run, path, records).ok()? {
        WorktreeObservation::Exact(reg) | WorktreeObservation::LegacyClaim(reg) => Some(reg),
        _ => None,
    }
}

pub(crate) fn read_records(dir: &RunDir) -> Result<af_core::Read, (String, u8)> {
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    Ok(af_core::read(&bytes, dir.run()))
}

pub(crate) fn secret(dir: &RunDir) -> Option<Vec<u8>> {
    const MAX_SECRET_BYTES: u64 = 4096;
    dir.read_sidecar_bounded("secret", MAX_SECRET_BYTES)
}

/// The token `approval_command` carries: a `revision_cap` with acks left
/// (bound to the revision count and delta, §10.2), else the latest leader
/// status report (§7.2).
pub(crate) fn token_of(dir: &RunDir, run: &str, records: &[Record]) -> Option<String> {
    let state = af_core::next::fold(records);
    match state.decide() {
        Decision::Blocked(Blocked::RevisionCap) => {
            let (count, digest) = state.revision_ack_due()?;
            Some(af_core::token::revision_cap_token(
                &secret(dir)?,
                run,
                count,
                &digest,
            ))
        }
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } => {
            let due = state.approval_due()?;
            Some(af_core::token::display_token(
                &secret(dir)?,
                run,
                &due.node,
                &due.sha256,
            ))
        }
        Decision::Blocked(Blocked::LeaderStatusDrift) => {
            let (_, digest) = project::latest_report(records)?;
            Some(af_core::token::approval_token(&secret(dir)?, run, &digest))
        }
        _ => None,
    }
}

/// The most bytes a reject reason carries (like a §35 decision answer).
const REJECT_TEXT_MAX: usize = 512;

// --- continue --------------------------------------------------------------------------

#[path = "command.rs"]
mod command;

pub(crate) fn command_binding_receipt(records: &[Record], run: &str, marker: &str) -> bool {
    command::binding_receipt(records, run, marker)
}

#[derive(Debug, Default)]
pub struct ContinueOpts {
    pub select: Select,
    pub take_over: bool,
    pub approve: Option<String>,
    pub reject: Option<String>,
    pub text: Option<String>,
    pub clear_stale_lock: bool,
    pub command: Option<String>,
    pub resolve_command: Option<String>,
    pub inspect_action: Option<String>,
    pub wait_max: Option<u64>,
    observe_only: bool,
    observe_deadline: Option<std::time::Instant>,
}

pub fn parse_continue(args: &[&str]) -> Option<ContinueOpts> {
    let mut o = ContinueOpts::default();
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" if o.select.run.is_none() => {
                let id = args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                o.select.run = Some((*id).to_owned());
                i += 1;
            }
            "--worktree" if o.select.worktree.is_none() => {
                o.select.worktree = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--approve" if o.approve.is_none() => {
                o.approve = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--reject" if o.reject.is_none() => {
                o.reject = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--text" if o.text.is_none() => {
                o.text = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--take-over" if !o.take_over => o.take_over = true,
            "--clear-stale-lock" if !o.clear_stale_lock => o.clear_stale_lock = true,
            "--command" if o.command.is_none() => {
                o.command = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--resolve-command" if o.resolve_command.is_none() => {
                let id = args.get(i + 1)?;
                if !crate::is_uuidv7(id) {
                    return None;
                }
                o.resolve_command = Some((*id).to_owned());
                i += 1;
            }
            "--inspect-action" if o.inspect_action.is_none() => {
                let kind = args.get(i + 1)?;
                if !matches!(*kind, "approve" | "takeover") {
                    return None;
                }
                o.inspect_action = Some((*kind).to_owned());
                i += 1;
            }
            "--wait-max" if o.wait_max.is_none() => {
                o.wait_max = Some(crate::attach::parse_seconds(args.get(i + 1)?)?);
                i += 1;
            }
            _ => return None,
        }
        i += 1;
    }
    let modes = usize::from(o.command.is_some())
        + usize::from(o.resolve_command.is_some())
        + usize::from(o.inspect_action.is_some());
    if modes > 1
        || (modes > 0
            && (o.take_over
                || o.approve.is_some()
                || o.reject.is_some()
                || o.clear_stale_lock
                || o.wait_max.is_some()))
    {
        return None;
    }
    // One decision per call; a reason only with a reject.
    if (o.approve.is_some() && o.reject.is_some()) || (o.text.is_some() && o.reject.is_none()) {
        return None;
    }
    Some(o)
}

struct Writer<'a> {
    dir: &'a RunDir,
    /// The run lock; released only around the controller verify (PR 10),
    /// whose long work runs outside it.
    lock: Option<RunLock>,
    /// Optional `commit.gate` held across `Effect::Done` (leader fast-forward + `run.done`).
    commit_gate: Option<crate::store::CommitGateLock>,
    run: String,
    records: Vec<Record>,
    appended: Vec<u64>,
    post_rename_pending: bool,
}

impl crate::interp::Ledger for Writer<'_> {
    fn records(&self) -> &[Record] {
        &self.records
    }

    fn push(&mut self, record: Map<String, Value>) -> Result<u64, (String, u8)> {
        Writer::push(self, record)
    }

    fn write(&self, subdir: &str, name: &str, bytes: &[u8]) -> Result<(), (String, u8)> {
        self.dir
            .write_in(self.lock(), subdir, name, bytes)
            .map_err(|e| (format!("cannot write {subdir}/{name}: {e}"), 1))
    }

    fn check_done_intent_gate(&mut self) -> Result<(), (String, u8)> {
        let gate = self
            .dir
            .lock_commit_gate(crate::store::COMMIT_GATE_TIMEOUT)
            .map_err(|e| {
                if e.kind() == io::ErrorKind::TimedOut {
                    (format!("busy: {e}"), 3)
                } else {
                    (format!("commit.gate: {e}"), 1)
                }
            })?;
        if self
            .dir
            .read_abort_intent()
            .map_err(|e| (format!("cannot stat abort.intent: {e}"), 1))?
            .is_some()
        {
            drop(gate);
            crate::scope::check_intent_under_lock(
                self.dir,
                self.dir.common(),
                &self.run,
                self.lock(),
            )?;
            return Err((
                format!("run_not_live: run {} has pending abort intent", self.run),
                2,
            ));
        }
        drop(gate);
        crate::scope::check_not_held(self.dir.common(), &self.run)?;
        Ok(())
    }

    fn begin_done_commit_gate(&mut self) -> Result<bool, (String, u8)> {
        let gate = self
            .dir
            .lock_commit_gate(crate::store::COMMIT_GATE_TIMEOUT)
            .map_err(|e| {
                if e.kind() == io::ErrorKind::TimedOut {
                    (format!("busy: {e}"), 3)
                } else {
                    (format!("commit.gate: {e}"), 1)
                }
            })?;
        if self
            .dir
            .read_abort_intent()
            .map_err(|e| (format!("cannot stat abort.intent: {e}"), 1))?
            .is_some()
        {
            drop(gate);
            return Ok(false);
        }
        self.commit_gate = gate;
        Ok(true)
    }

    fn promote_done_intent(&mut self) -> (String, u8) {
        if let Err(e) = crate::scope::check_intent_under_lock(
            self.dir,
            self.dir.common(),
            &self.run,
            self.lock(),
        ) {
            return e;
        }
        (
            format!("run_not_live: run {} has pending abort intent", self.run),
            2,
        )
    }

    fn end_done_commit_gate(&mut self) {
        self.commit_gate = None;
    }

    fn run_done_committed(&mut self) -> bool {
        if self.post_rename_pending {
            return true;
        }
        match self.reload() {
            Ok(()) => self
                .records
                .iter()
                .any(|r| matches!(r.payload, Payload::RunDone(_))),
            // Fail closed on reload error so an already-published `run.done` can NEVER cause rollback (`#85` M1).
            Err(_) => true,
        }
    }
}

impl Writer<'_> {
    fn lock(&self) -> &RunLock {
        self.lock.as_ref().expect("the run lock is held")
    }

    fn release(&mut self) {
        self.commit_gate = None;
        self.lock = None;
    }

    fn acquire(&mut self) -> Result<(), (String, u8)> {
        self.lock = Some(crate::scope::acquire_run_lock(self.dir, &self.run)?);
        self.after_acquire()
    }

    fn acquire_with_budget(
        &mut self,
        budget: &std::cell::RefCell<crate::attach::WaitBudget>,
    ) -> Result<bool, (String, u8)> {
        let dl = budget.borrow_mut().next_lock_deadline();
        let Some(dl) = dl else {
            self.acquire()?;
            return Ok(true);
        };
        match self.dir.try_lock_until(dl) {
            Ok(lock) => {
                self.lock = Some(lock);
                self.after_acquire()?;
                Ok(true)
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted || af_sandbox::interrupted() => {
                Err(("interrupted; nothing was recorded".into(), 130))
            }
            Err(e) if e.kind() == io::ErrorKind::TimedOut => Ok(false),
            Err(e) => Err((format!("run lock: {e}"), 1)),
        }
    }

    fn after_acquire(&mut self) -> Result<(), (String, u8)> {
        crate::scope::check_intent_under_lock(self.dir, self.dir.common(), &self.run, self.lock())?;
        self.reload()?;
        let has_done = self
            .records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)));
        crate::leader_ff::reconcile_pending_for_run(self.dir.common(), &self.run, has_done)
            .map_err(|e| (format!("leader_ff recovery failed: {e}"), 1))?;
        crate::scope::check_not_held(self.dir.common(), &self.run)?;
        if crate::scope::is_run_paused(&self.records) {
            return Err((format!("run_not_live: run {} is paused", self.run), 2));
        }
        Ok(())
    }

    fn reload(&mut self) -> Result<(), (String, u8)> {
        let read = read_records(self.dir)?;
        if read.error.is_some() {
            return Err((
                "the ledger became unreadable under the run lock".to_owned(),
                1,
            ));
        }
        self.records = read.ledger.records;
        self.post_rename_pending = false;
        Ok(())
    }

    fn push(&mut self, mut record: Map<String, Value>) -> Result<u64, (String, u8)> {
        let is_done = record.get("type").and_then(Value::as_str) == Some("run.done");
        record.insert("run".into(), json!(self.run));
        let tail = self
            .records
            .last()
            .map_or(af_core::GENESIS.to_owned(), |r| r.hash.clone());
        match self.dir.append_locked_with_gate(
            self.lock(),
            record,
            &tail,
            self.commit_gate.as_ref(),
        ) {
            Ok(seq) => {
                self.appended.push(seq);
                if let Err(e) = self.reload() {
                    if is_done {
                        self.post_rename_pending = true;
                    }
                    return Err(e);
                }
                Ok(seq)
            }
            Err(AppendError::AbortedIntent) => {
                self.commit_gate = None;
                let _ = crate::scope::check_intent_under_lock(
                    self.dir,
                    self.dir.common(),
                    &self.run,
                    self.lock(),
                );
                Err((
                    "run_not_live: run has pending abort intent; nothing more appended".to_owned(),
                    2,
                ))
            }
            Err(AppendError::Conflict) => Err((
                "the ledger changed under the run lock; nothing more appended".to_owned(),
                1,
            )),
            Err(AppendError::Io(e)) => {
                if e.kind() == io::ErrorKind::TimedOut {
                    Err((format!("busy: {e}"), 3))
                } else {
                    Err((format!("cannot append: {e}"), 1))
                }
            }
            Err(AppendError::DurabilityPending(e)) => {
                if is_done {
                    self.post_rename_pending = true;
                }
                Err((format!("cannot sync ledger directory after append: {e}"), 1))
            }
        }
    }
}

fn rec(kind: &str, payload: Value, task: Option<&str>, attempt: Option<u64>) -> Map<String, Value> {
    start::record(kind, payload, start::controller_actor(), task, attempt)
}

/// The run's session attempt `(task, n)`: its task's latest reservation. In
/// a graph with a fan_out the session's task is `_run` and a slice's
/// reservation is never the session's (unit brief O9); in every other graph
/// every attempt is that task's — the run's latest.
fn latest_attempt(records: &[Record]) -> Option<(String, u64)> {
    af_core::next::session_reserved(records).map(|a| (a.task.clone(), a.attempt))
}

/// §34 r1 10: the stderr line of a `continue` that took a rework edge into
/// the work node — display only (the JSON report is unchanged, and nothing
/// here is a Decision input). It names what brings the render (§33.7,
/// 2026-11-12), never a command that is refused without the new token.
fn rework_hint(records: &[Record], appended: &[u64], ws: Option<&str>) -> Option<String> {
    let took = records.iter().any(|r| {
        appended.contains(&r.seq)
            && matches!(&r.payload, Payload::EdgeTaken(e)
                if e.class == af_core::record::EdgeClass::Rework)
    });
    if !took {
        return None;
    }
    let src = af_core::render::rework_sources(&af_core::next::fold(records))?;
    let task = latest_attempt(records).map_or_else(|| "<task>".to_owned(), |(t, _)| t);
    // A gate re-run (`rerun_on_fail`) is the same gate failing again.
    let mut gates: Vec<Option<&str>> = src
        .verify
        .iter()
        .map(|(_, v)| v.stack_id.as_deref())
        .collect();
    af_core::sort::ord(&mut gates);
    gates.dedup();
    let ws = ws.unwrap_or("int-<run>");
    // A figure-out report (proposal figure-out-graph §3.1·§3.4): what sent it back.
    let what = match (&src.findings, &src.rejection) {
        (Some((_, f)), _) => format!(
            "the report is not bound ({})",
            f.unbound
                .iter()
                .map(|u| u.name())
                .collect::<Vec<_>>()
                .join(", ")
        ),
        (None, Some(_)) => "the user rejected the report".to_owned(),
        (None, None) => format!(
            "{} reviewer(s) requested changes, {} gate(s) failed",
            src.reviews.len(),
            gates.len()
        ),
    };
    Some(format!(
        "rework: {what} — the reasons are in the new work render: \
         the agent-flow hook hands it with its AF_ATTEMPT_TOKEN to the session bound to this run right after this \
         command (if the host moved this command to the background: after the next tool call), and again after \
         each `af continue --worktree {ws}`; with that token set, `af render --task {task}` prints it"
    ))
}

/// §33.14: a verify of another process is still running — say so in
/// `status_json` (`reason`, `detail`); nothing else changes.
fn mark_verify_running(
    common: &Path,
    status: &mut Value,
    records: &[Record],
    run: &str,
    decision: &Decision,
) {
    mark_running_with_wait(common, status, records, run, decision, None);
}

fn mark_running_with_wait(
    common: &Path,
    status: &mut Value,
    records: &[Record],
    run: &str,
    decision: &Decision,
    waited_s: Option<u64>,
) {
    if let Some(note) = crate::verify::running_note_with_wait(
        Some(common),
        records,
        run,
        decision,
        status["next_command"].as_str(),
        waited_s,
    ) {
        status["reason"] = json!("verify_running");
        status["detail"] = json!(note);
    } else if let Some(note) = crate::review::running_note(
        Some(common),
        records,
        run,
        decision,
        status["next_command"].as_str(),
        waited_s,
    ) {
        status["reason"] = json!("review_running");
        status["detail"] = json!(note);
    } else if *decision == Decision::Blocked(Blocked::ReviewUnavailable)
        && status["reason"] == "review_unavailable"
        && let Some(note) = RunDir::open(common, run)
            .ok()
            .and_then(|dir| crate::review_unavailable::detail(&dir, records))
    {
        status["detail"] = match status["detail"].as_str() {
            Some(own) => json!(format!("{own}; {note}")),
            None => json!(note),
        };
    }
}

/// §35 8: the stderr lines of the decision channel — display only.
fn decision_hints(
    records: &[Record],
    decision: &Decision,
    observed: &Map<String, Value>,
    ws: Option<&str>,
) -> Vec<String> {
    let ws = ws.unwrap_or("int-<run>");
    let mut out = Vec::new();
    if let Some(ignored) = observed
        .get("handoff")
        .and_then(|h| h.get("decisions_ignored"))
        .and_then(Value::as_array)
    {
        let ids: Vec<&str> = ignored.iter().filter_map(Value::as_str).collect();
        out.push(format!(
            "decisions: {} already declared (or over the run's limit) — an id keeps its first question; use a new id",
            ids.join(", ")
        ));
    }
    let open = af_core::decisions::open_blocking(records);
    let due = af_core::next::fold(records).approval_due();
    match decision {
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } if open.is_empty() && due.is_some() => out.push(format!(
            "waiting for the user: the report .agent-flow/findings.md (sha256 {}) waits for their decision — af status --worktree {ws}",
            due.as_ref().map_or("", |d| d.sha256.as_str())
        )),
        Decision::Wait {
            on: af_core::WaitOn::UserDecisionPending,
        } => out.push(format!(
            "waiting for the user: {} open blocking decision(s) ({}) — af status --worktree {ws}",
            open.len(),
            open.iter().map(|(_, id)| *id).collect::<Vec<_>>().join(", ")
        )),
        Decision::Wait {
            on: af_core::WaitOn::HandoffPending,
        } => out.push(format!(
            "handoff_pending: write .agent-flow-scratch/handoff.json bound to the new commit with open_decisions \
             stated (an empty array if none), then af continue --worktree {ws}"
        )),
        Decision::Wait {
            on: af_core::WaitOn::SkillReadPending,
        } => {
            let missing = af_core::next::fold(records).missing_required_skill_reads_current();
            let list = missing
                .iter()
                .map(|(s, f)| format!("{s}/{f}"))
                .collect::<Vec<_>>()
                .join(", ");
            out.push(format!(
                "skill_read_pending: read required index-mode skill file(s) in full ({list}), then af continue --worktree {ws}"
            ));
        }
        Decision::Blocked(Blocked::ProviderUnavailable {
            category: af_core::taxonomy::ProviderCategory::Auth,
            exhausted: true,
            ..
        }) if stopped_by_reviewer(records) => out.push(format!(
            "provider_unavailable: stopped on a reviewer login failure — fix the login, then from the project root, outside the worker session, \
             af policy override provider_retry.max <n> --worktree {ws} --run {} and af continue --worktree {ws} \
             (<n>: not the current value, at least this review's provider errors so far, at most the run's pinned override_max)",
            ws.trim_start_matches("int-")
        )),
        Decision::Done => {
            let left = af_core::decisions::open_non_blocking(records);
            if !left.is_empty() {
                out.push(format!(
                    "done with {} open non-blocking decision(s): {} — tell the user",
                    left.len(),
                    left.iter().map(|(_, id)| *id).collect::<Vec<_>>().join(", ")
                ));
            }
        }
        _ => {}
    }
    out
}

fn stopped_by_reviewer(records: &[Record]) -> bool {
    records
        .iter()
        .rev()
        .find_map(|record| match &record.payload {
            Payload::ProviderError(error) => Some(error.kind),
            _ => None,
        })
        .is_some_and(|kind| kind == af_core::taxonomy::ProviderKind::Reviewer)
}

fn target_changed_paths(records: &[Record]) -> Option<Vec<String>> {
    if runsel::ended(records) {
        return None;
    }
    let tree = records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceTree(t) => Some(t),
        _ => None,
    })?;
    if !tree.clean || tree.sha != tree.diff.target_oid || tree.diff.target_oid == tree.diff.base_oid
    {
        return None;
    }
    let tree_hash = tree.tree_hash.as_deref().unwrap_or(&tree.sha);
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceIntegrity(i)
            if i.sha == tree.sha && i.tree_hash.as_deref().unwrap_or(&i.sha) == tree_hash =>
        {
            Some(
                i.flags
                    .verification_target_changed
                    .as_ref()
                    .map(|f| f.paths.clone()),
            )
        }
        _ => None,
    })?
}

fn target_changed_exit(selector: &str, run: &str) -> String {
    format!(
        "restore the changed target paths to their base state in a new commit in the int ws \
         (e.g. `git revert` or restore from base); the new HEAD makes this verdict stale and \
         `af continue {selector}` re-verifies it (consumes rework and graph_fuel; once the cap \
         is exhausted, run `af abort --run {run}` and start a new run)"
    )
}

fn target_changed_notice(paths: &[String], selector: &str, run: &str) -> String {
    let named: Vec<String> = paths.iter().map(|p| format!("{p:?}")).collect();
    format!(
        "integrity: verification_target_changed — {} changed in the verified commits (a stack profile or \
         .agent-flow/stacks.local.yaml: this run is judged by its pinned copy, but a merge would make the \
         change the next run's pin), so done stays blocked on integrity. Exit: {}",
        named.join(", "),
        target_changed_exit(selector, run)
    )
}

fn stale_lock_min_age(records: &[Record]) -> Option<u64> {
    records.iter().find_map(|r| match &r.payload {
        Payload::PolicyPinned(l) => l.stale_lock_min_age_s,
        _ => None,
    })
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The run's int ws index.lock: `(entry name, absolute path)`.
fn index_lock(common: &Path, ws_name: &str, ws_path: &Path) -> (String, PathBuf) {
    let entry = af_boundary::repo::registration(common, ws_path)
        .map_or_else(|| ws_name.to_owned(), |r| r.entry);
    let path = common.join("worktrees").join(&entry).join("index.lock");
    (entry, path)
}

/// The fault seam of `continue` (design §19 T3): `AF_TEST_CONTINUE_FAULT=<step>`.
fn continue_fault(step: &str) -> bool {
    std::env::var("AF_TEST_CONTINUE_FAULT").is_ok_and(|v| v == step)
}

/// How many times `continue` re-measures the leader when the ledger tail
/// moved between its measurement and the run lock (§5 "쓰기" v2.10.10 CAS).
const OBSERVE_ROUNDS: usize = 5;

type LeaderMeasure = Option<Result<observe::Measured, (UnmeasuredReason, String)>>;

fn measure_leader(w: &Where, ctl: Option<&Ctl>, wanted: bool) -> LeaderMeasure {
    if !wanted {
        return None;
    }
    Some(match ctl {
        None => Err((
            UnmeasuredReason::GitUnpinned,
            "git is not pinned".to_owned(),
        )),
        Some(ctl) => observe::measure(&w.leader, &w.common, ctl)
            .map_err(|e| (UnmeasuredReason::GitFailed, e)),
    })
}

/// Whether the latest leader fact of the ledger is `leader.unmeasured`.
fn leader_unmeasured(records: &[Record]) -> bool {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::LeaderObserved(_) => Some(false),
            Payload::LeaderUnmeasured(_) => Some(true),
            _ => None,
        })
        .unwrap_or(false)
}

/// The latest recorded `bundle.observed` state (`same` until one says otherwise:
/// `start` wrote the copy it pinned).
fn latest_bundle_state(records: &[Record]) -> BundleState {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::BundleObserved(b) => Some(b.state),
            _ => None,
        })
        .unwrap_or(BundleState::Same)
}

/// The stale `index.lock` `--clear-stale-lock` removes: the entry dir fd,
/// the pinned registration identity, the ledger path, and the file identity it was judged by.
struct StaleLock {
    entry_dir: std::os::fd::OwnedFd,
    ws_dir: PathBuf,
    entry_path: PathBuf,
    entry_dev: u64,
    entry_ino: u64,
    rel: String,
    display: PathBuf,
    dev: u64,
    ino: u64,
    mtime: i64,
    mtime_nsec: i64,
    age: u64,
}

fn verify_registered_entry_dirfd(
    entry_fd: &std::os::fd::OwnedFd,
    entry_path: &Path,
    expected_entry_dev: u64,
    expected_entry_ino: u64,
    ws_path: &Path,
    display: &Path,
) -> Result<(), (String, u8)> {
    use rustix::fs::{Mode, OFlags};
    use std::io::Read as _;
    let fst = rustix::fs::fstat(entry_fd)
        .map_err(|e| (format!("{}: fstat failed: {e}", entry_path.display()), 1))?;
    if !rustix::fs::FileType::from_raw_mode(fst.st_mode).is_dir()
        || dev_id(fst.st_dev) != expected_entry_dev
        || fst.st_ino != expected_entry_ino
    {
        return Err((
            format!(
                "{} registration directory identity mismatch — not removed",
                display.display()
            ),
            2,
        ));
    }
    let gfd = rustix::fs::openat(
        entry_fd,
        "gitdir",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| {
        (
            format!(
                "{} registration gitdir unreadable ({e}) — not removed",
                display.display()
            ),
            2,
        )
    })?;
    let gst = rustix::fs::fstat(&gfd).map_err(|e| {
        (
            format!("{}: gitdir fstat failed: {e}", display.display()),
            1,
        )
    })?;
    if !rustix::fs::FileType::from_raw_mode(gst.st_mode).is_file() {
        return Err((
            format!(
                "{} gitdir is not a regular file — not removed",
                display.display()
            ),
            2,
        ));
    }
    let mut buf = Vec::new();
    std::fs::File::from(gfd)
        .take(4097)
        .read_to_end(&mut buf)
        .map_err(|e| {
            (
                format!(
                    "{} gitdir read failed: {e} — not removed",
                    display.display()
                ),
                1,
            )
        })?;
    if buf.len() > 4096 {
        return Err((
            format!(
                "{} gitdir exceeds maximum length — not removed",
                display.display()
            ),
            2,
        ));
    }
    let s = std::str::from_utf8(&buf).map_err(|_| {
        (
            format!(
                "{} gitdir is not valid UTF-8 — not removed",
                display.display()
            ),
            2,
        )
    })?;
    let line_str = s.lines().next().unwrap_or("").trim_end_matches('\r').trim();
    let gd_raw = Path::new(line_str);
    let gd_abs = if gd_raw.is_absolute() {
        gd_raw.to_path_buf()
    } else {
        entry_path.join(gd_raw)
    };
    if gd_abs.file_name() != Some(std::ffi::OsStr::new(".git")) {
        return Err((
            format!(
                "{} gitdir does not point to <worktree>/.git — not removed",
                display.display()
            ),
            2,
        ));
    }
    let Some(reg_ws) = gd_abs.parent() else {
        return Err((
            format!(
                "{} gitdir has no worktree parent — not removed",
                display.display()
            ),
            2,
        ));
    };
    let ws_fd = rustix::fs::open(
        ws_path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| {
        (
            format!(
                "{} workspace open failed: {e} — not removed",
                display.display()
            ),
            2,
        )
    })?;
    let ws_st = rustix::fs::fstat(&ws_fd).map_err(|e| {
        (
            format!(
                "{} workspace fstat failed: {e} — not removed",
                display.display()
            ),
            1,
        )
    })?;
    let reg_ws_meta = std::fs::symlink_metadata(reg_ws).map_err(|e| {
        (
            format!(
                "{} registered workspace unreadable ({e}) — not removed",
                display.display()
            ),
            2,
        )
    })?;
    if !reg_ws_meta.is_dir() {
        return Err((
            format!(
                "{} registered workspace is not a directory — not removed",
                display.display()
            ),
            2,
        ));
    }
    let reg_ws_st = rustix::fs::stat(reg_ws).map_err(|e| {
        (
            format!(
                "{} registered workspace stat failed: {e} — not removed",
                display.display()
            ),
            2,
        )
    })?;
    if reg_ws_st.st_dev != ws_st.st_dev || reg_ws_st.st_ino != ws_st.st_ino {
        return Err((
            format!(
                "{} gitdir target workspace mismatch — not removed",
                display.display()
            ),
            2,
        ));
    }
    let dotgit_fd = rustix::fs::openat(
        &ws_fd,
        ".git",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| {
        (
            format!(
                "{} workspace .git unreadable ({e}) — not removed",
                display.display()
            ),
            2,
        )
    })?;
    let dgst = rustix::fs::fstat(&dotgit_fd).map_err(|e| {
        (
            format!(
                "{} workspace .git fstat failed: {e} — not removed",
                display.display()
            ),
            1,
        )
    })?;
    if !rustix::fs::FileType::from_raw_mode(dgst.st_mode).is_file() {
        return Err((
            format!(
                "{} workspace .git is not a regular file — not removed",
                display.display()
            ),
            2,
        ));
    }
    let mut dg_buf = Vec::new();
    std::fs::File::from(dotgit_fd)
        .take(4097)
        .read_to_end(&mut dg_buf)
        .map_err(|e| {
            (
                format!(
                    "{} workspace .git read failed: {e} — not removed",
                    display.display()
                ),
                1,
            )
        })?;
    if dg_buf.len() > 4096 {
        return Err((
            format!(
                "{} workspace .git exceeds maximum length — not removed",
                display.display()
            ),
            2,
        ));
    }
    let dg_s = std::str::from_utf8(&dg_buf).map_err(|_| {
        (
            format!(
                "{} workspace .git is not valid UTF-8 — not removed",
                display.display()
            ),
            2,
        )
    })?;
    let dg_line = dg_s.lines().next().unwrap_or("").trim_end_matches('\r');
    let Some(back_raw) = dg_line.strip_prefix("gitdir:").map(str::trim) else {
        return Err((
            format!(
                "{} workspace .git lacks gitdir pointer — not removed",
                display.display()
            ),
            2,
        ));
    };
    let back_p = if Path::new(back_raw).is_absolute() {
        PathBuf::from(back_raw)
    } else {
        ws_path.join(back_raw)
    };
    let back_meta = std::fs::symlink_metadata(&back_p).map_err(|e| {
        (
            format!(
                "{} workspace .git back-target unreadable ({e}) — not removed",
                display.display()
            ),
            2,
        )
    })?;
    if !back_meta.is_dir() {
        return Err((
            format!(
                "{} workspace .git back-target is not a directory — not removed",
                display.display()
            ),
            2,
        ));
    }
    let back_st = rustix::fs::stat(&back_p).map_err(|e| {
        (
            format!(
                "{} workspace .git back-target stat failed: {e} — not removed",
                display.display()
            ),
            2,
        )
    })?;
    if back_st.st_dev != fst.st_dev || back_st.st_ino != fst.st_ino {
        return Err((
            format!(
                "{} two-way worktree registration identity mismatch — not removed",
                display.display()
            ),
            2,
        ));
    }
    Ok(())
}

fn stale_lock(
    w: &Where,
    reg: &af_boundary::repo::Registration,
    ws_path: &Path,
    min: u64,
) -> Result<Option<StaleLock>, (String, u8)> {
    use rustix::fs::{AtFlags, Mode, OFlags};
    let entry_path = w.common.join("worktrees").join(&reg.entry);
    let display = entry_path.join("index.lock");
    let matched = af_boundary::repo::entry_matches(&entry_path, reg.dev, reg.ino, reg.btime_ns)
        .map_err(|e| (format!("{}: {e}", entry_path.display()), 1))?;
    if !matched {
        return Err((
            format!(
                "{} does not match pinned worktree registration identity — not removed",
                display.display()
            ),
            2,
        ));
    }
    let fd = rustix::fs::open(
        &entry_path,
        OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY,
        Mode::empty(),
    )
    .map_err(|e| (format!("{}: {e}", entry_path.display()), 1))?;
    let fst = rustix::fs::fstat(&fd).map_err(|e| (format!("{}: {e}", entry_path.display()), 1))?;
    let entry_meta = std::fs::symlink_metadata(&entry_path)
        .map_err(|e| (format!("{}: {e}", entry_path.display()), 1))?;
    use std::os::unix::fs::MetadataExt as _;
    if !entry_meta.is_dir()
        || dev_id(fst.st_dev) != entry_meta.dev()
        || fst.st_ino != entry_meta.ino()
    {
        return Err((
            format!(
                "{} registration directory changed concurrently — not removed",
                display.display()
            ),
            2,
        ));
    }
    let entry_dev = dev_id(fst.st_dev);
    let entry_ino = fst.st_ino;
    verify_registered_entry_dirfd(&fd, &entry_path, entry_dev, entry_ino, ws_path, &display)?;

    let st = match rustix::fs::statat(&fd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err((format!("{}: {e}", display.display()), 1)),
    };
    if rustix::fs::FileType::from_raw_mode(st.st_mode) != rustix::fs::FileType::RegularFile {
        return Err((
            format!("{} is not a regular file — not removed", display.display()),
            2,
        ));
    }
    match crate::reconcile::outside_git_using_worktree_checked(ws_path, &entry_path) {
        Ok(false) => {}
        Ok(true) => {
            return Err((
                format!(
                    "{} is held by a git process outside scope (git_running_outside_scope) — not removed",
                    display.display()
                ),
                2,
            ));
        }
        Err(why) => {
            return Err((
                format!(
                    "{} cannot be verified safe ({why}) — not removed",
                    display.display()
                ),
                2,
            ));
        }
    }
    let mtime = st.st_mtime;
    #[allow(clippy::unnecessary_cast)]
    let mtime_nsec = st.st_mtime_nsec as i64;
    let age = now_secs().saturating_sub(u64::try_from(mtime).unwrap_or(0));
    if age < min {
        return Err((
            format!(
                "{} is younger than policy.stale_lock_min_age_s ({age}s < {min}s): a git process may \
                 still hold it — not removed",
                display.display()
            ),
            2,
        ));
    }
    Ok(Some(StaleLock {
        entry_dir: fd,
        ws_dir: ws_path.to_path_buf(),
        entry_path,
        entry_dev,
        entry_ino,
        rel: format!("worktrees/{}/index.lock", reg.entry),
        display,
        dev: dev_id(st.st_dev),
        ino: st.st_ino,
        mtime,
        mtime_nsec,
        age,
    }))
}

/// `st_dev` as an identity value (`u64` on Linux, `i32` on macOS — §32.x
/// feat/1b-darwin-port; only ever compared for equality).
#[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)]
fn dev_id(dev: rustix::fs::Dev) -> u64 {
    dev as u64
}

impl StaleLock {
    /// Remove the lock if it is still the file judged stale (identity and
    /// two-way registration re-checked through the entry dir fd right before unlink).
    #[allow(clippy::unnecessary_cast)]
    fn remove(&self) -> Result<(), (String, u8)> {
        use rustix::fs::AtFlags;
        verify_registered_entry_dirfd(
            &self.entry_dir,
            &self.entry_path,
            self.entry_dev,
            self.entry_ino,
            &self.ws_dir,
            &self.display,
        )?;
        match crate::reconcile::outside_git_using_worktree_checked(&self.ws_dir, &self.entry_path) {
            Ok(false) => {}
            Ok(true) => {
                return Err((
                    format!(
                        "{} is held by a git process outside scope (git_running_outside_scope) — not removed",
                        self.display.display()
                    ),
                    2,
                ));
            }
            Err(why) => {
                return Err((
                    format!(
                        "{} cannot be verified safe ({why}) — not removed",
                        self.display.display()
                    ),
                    2,
                ));
            }
        }
        match rustix::fs::statat(&self.entry_dir, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
            Err(rustix::io::Errno::NOENT) => return Ok(()),
            Err(e) => return Err((format!("{}: {e}", self.display.display()), 1)),
            Ok(st)
                if dev_id(st.st_dev) != self.dev
                    || st.st_ino != self.ino
                    || st.st_mtime != self.mtime
                    || (st.st_mtime_nsec as i64) != self.mtime_nsec =>
            {
                return Err((
                    format!(
                        "{} changed while it was judged — not removed (a git process holds it)",
                        self.display.display()
                    ),
                    2,
                ));
            }
            Ok(_) => {}
        }
        match rustix::fs::unlinkat(&self.entry_dir, "index.lock", AtFlags::empty()) {
            Ok(()) | Err(rustix::io::Errno::NOENT) => Ok(()),
            Err(e) => Err((format!("cannot remove {}: {e}", self.display.display()), 1)),
        }
    }
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

const OBSERVE_LOCK_HELD: &str = "run lock held during bounded managed observation";

pub(crate) fn observe_for_managed(run: &str) -> Result<(), (String, u8)> {
    observe_for_managed_bounded(run, None).map(|_| ())
}

fn observe_for_managed_bounded(
    run: &str,
    deadline: Option<std::time::Instant>,
) -> Result<bool, (String, u8)> {
    if deadline.is_some_and(|dl| std::time::Instant::now() >= dl) {
        return Ok(false);
    }
    let opts = ContinueOpts {
        select: Select {
            run: Some(run.into()),
            worktree: None,
        },
        observe_only: true,
        observe_deadline: deadline,
        ..Default::default()
    };
    match continue_cmd(&opts) {
        Ok(_) => Ok(true),
        Err((msg, _)) if msg == OBSERVE_LOCK_HELD => Ok(false),
        Err(e) => Err(e),
    }
}

fn wait_for_verify(
    common: &Path,
    dir: &RunDir,
    run: &str,
    sha: &str,
    before: &Decision,
    deadline: std::time::Instant,
) -> Result<crate::attach::Waited, (String, u8)> {
    let read = read_records(dir)?;
    let root = verify::read_root(Some(common), &read.ledger.records, run);
    let mut tracked: Vec<(u32, u64)> = root
        .as_deref()
        .map(|r| verify::in_flight_owners(r, &read.ledger.records, sha))
        .unwrap_or_default();
    let mut last_len = read.ledger.records.len();
    crate::attach::wait(
        dir,
        run,
        deadline,
        &mut |records| {
            let Some(root) = root.as_deref() else {
                return false;
            };
            if records.len() != last_len {
                last_len = records.len();
                for owner in verify::in_flight_owners(root, records, sha) {
                    if !tracked.contains(&owner) {
                        tracked.push(owner);
                    }
                }
            }
            if crate::attach::any_running(&tracked) {
                return true;
            }
            verify::any_in_flight_owner_alive(common, root, records, run, sha)
        },
        &mut |records| af_core::next::fold(records).decide() != *before,
    )
}

fn wait_for_review(
    common: &Path,
    dir: &RunDir,
    run: &str,
    before: &Decision,
    deadline: std::time::Instant,
) -> Result<crate::attach::Waited, (String, u8)> {
    let read = read_records(dir)?;
    let root = verify::read_root(Some(common), &read.ledger.records, run);
    let mut tracked: Vec<(u32, u64)> = root
        .as_deref()
        .and_then(crate::review::live_owner)
        .into_iter()
        .collect();
    crate::attach::wait(
        dir,
        run,
        deadline,
        &mut |_| {
            if let Some(root) = root.as_deref()
                && let Some(owner) = crate::review::live_owner(root)
                && !tracked.contains(&owner)
            {
                tracked.push(owner);
            }
            crate::attach::any_running(&tracked)
        },
        &mut |records| af_core::next::fold(records).decide() != *before,
    )
}

fn lock_held_detail(next: &str, appended_len: usize) -> String {
    if appended_len == 0 {
        format!(
            "the run lock is held by another process; this call waited for it until its bound and wrote \
             nothing; the run is not stuck — do not end the session; run `{next}` again"
        )
    } else {
        format!(
            "the run lock is held by another process; this call wrote {appended_len} earlier record(s) \
             before waiting until its bound; the run is not stuck — do not end the session; run `{next}` again"
        )
    }
}

fn lock_held_outcome(
    dir: &RunDir,
    run: &str,
    ws: Option<&str>,
    principal: Principal,
    appended: &[u64],
) -> Outcome {
    let read = read_records(dir)?;
    let raw_decision = af_core::decide_read(&read);
    let decision = if read.error.is_none() {
        project::shown(&read.ledger.records, &raw_decision)
    } else {
        raw_decision
    };
    let body = json!({
        "run": run,
        "decision": decision,
        "appended": appended,
        "observed": {"lock": "held_by_another_process"},
    });
    let mut out = line(&body);
    if let Some(name) = ws.filter(|_| read.error.is_none()) {
        let records = &read.ledger.records;
        let token = (principal == Principal::Human)
            .then(|| token_of(dir, run, records))
            .flatten();
        let mut status = project::status_json(run, name, records, &decision, token.as_deref());
        let next = status["next_command"]
            .as_str()
            .unwrap_or("af continue")
            .to_owned();
        status["reason"] = json!("lock_held");
        status["detail"] = json!(lock_held_detail(&next, appended.len()));
        out.push_str(&project::v1_lines(&status));
    }
    Ok((out, crate::exit_code(&decision)))
}

struct WaitOutcome<'a> {
    kind: &'static str,
    waited: crate::attach::Waited,
    waited_s: u64,
    appended: &'a [u64],
}

fn waiter_outcome(
    w: &Where,
    dir: &RunDir,
    run: &str,
    principal: Principal,
    wait: WaitOutcome<'_>,
) -> Outcome {
    let WaitOutcome {
        kind,
        waited,
        waited_s,
        appended,
    } = wait;
    let read = read_records(dir)?;
    let raw_decision = af_core::decide_read(&read);
    let decision = if read.error.is_none() {
        project::shown(&read.ledger.records, &raw_decision)
    } else {
        raw_decision
    };
    let ws = runsel::integration_ws(&read.ledger.records);
    let mut observed = Map::new();
    observed.insert("waited_s".into(), json!(waited_s));
    observed.insert(
        "wait_result".into(),
        json!(match waited {
            crate::attach::Waited::Settled => "settled",
            crate::attach::Waited::OwnerGone => "owner_gone",
            crate::attach::Waited::Deadline => "deadline",
            crate::attach::Waited::Unreadable => "unreadable",
        }),
    );
    let ended = read.error.is_none() && runsel::ended(&read.ledger.records);
    match waited {
        crate::attach::Waited::Settled if !ended && read.error.is_none() => {
            observed.insert("deferred".into(), json!("continue"));
            observed.insert("deferred_reason".into(), json!("result_arrived"));
        }
        crate::attach::Waited::OwnerGone if !ended && read.error.is_none() => {
            observed.insert("deferred".into(), json!(kind));
            observed.insert("deferred_reason".into(), json!("owner_gone"));
        }
        _ => {}
    }
    let body = json!({
        "run": run,
        "decision": decision,
        "appended": appended,
        "observed": observed,
    });
    let mut out = line(&body);
    if let Some((name, _, _, _)) = ws.as_ref().filter(|_| read.error.is_none()) {
        let records = &read.ledger.records;
        let token = (principal == Principal::Human)
            .then(|| token_of(dir, run, records))
            .flatten();
        let mut status = project::status_json(run, name, records, &decision, token.as_deref());
        let pending = project::finish_pending(records, &af_core::next::fold(records).decide());
        let fallback_next = format!("af continue --worktree {name}");
        let next = status["next_command"]
            .as_str()
            .unwrap_or(&fallback_next)
            .to_owned();
        match waited {
            crate::attach::Waited::Deadline => {
                mark_running_with_wait(
                    &w.common,
                    &mut status,
                    records,
                    run,
                    &decision,
                    Some(waited_s),
                );
            }
            crate::attach::Waited::Settled if !ended => {
                if !pending {
                    status["reason"] = json!("result_arrived");
                    status["detail"] = json!(format!(
                        "result arrived while waiting; this call waited {waited_s}s and starts no job; \
                         the run is not stuck — do not end the session; run `{next}` to continue"
                    ));
                }
            }
            crate::attach::Waited::OwnerGone if !ended => {
                status["reason"] = json!(format!("{kind}_owner_gone"));
                status["detail"] = json!(format!(
                    "the process that was running the {kind} ended without a result; this call waited \
                     {waited_s}s and starts no job; the run is not stuck — do not end the session; \
                     run `{next}` to restart it"
                ));
            }
            _ => {}
        }
        out.push_str(&project::v1_lines(&status));
    }
    Ok((out, crate::exit_code(&decision)))
}

#[derive(Default)]
struct ContinueProgress {
    target: Option<(PathBuf, String)>,
    collected: Vec<Value>,
    delegate: Cell<bool>,
}

#[derive(serde::Serialize, serde::Deserialize)]
pub(crate) struct ContinueResult {
    outcome: Outcome,
    appended: Vec<u64>,
    collected: Vec<Value>,
}

#[cfg(target_os = "linux")]
impl ContinueResult {
    pub(crate) fn abort_if_ok(&mut self, msg: impl Into<String>, code: u8) {
        if self.outcome.is_ok() {
            self.outcome = Err((msg.into(), code));
        }
    }
}

pub fn continue_entry(opts: &ContinueOpts) -> Outcome {
    #[cfg(target_os = "linux")]
    if let Some((target, output)) = crate::scope::continue_result_output()? {
        use std::io::Write;

        struct DelegateInterruptGuard;
        impl Drop for DelegateInterruptGuard {
            fn drop(&mut self) {
                af_sandbox::interrupt_handlers(false);
            }
        }
        af_sandbox::interrupt_handlers(true);
        let _interrupt_guard = DelegateInterruptGuard;

        let (mut result, _) = run_continue(opts, Some(&target));
        if af_sandbox::interrupted() && result.outcome.is_ok() {
            result.outcome = Err(("interrupted; delegated continue stopped".into(), 130));
        }
        let mut output = io::BufWriter::new(output);
        serde_json::to_writer(&mut output, &result)
            .map_err(|e| (format!("cannot send delegated continue result: {e}"), 1))?;
        output
            .flush()
            .map_err(|e| (format!("cannot send delegated continue result: {e}"), 1))?;
        return Ok((String::new(), 0));
    }

    let (mut result, delegate) = run_continue(opts, None);
    let delegated = delegate.is_some();
    if let Some((common, run)) = delegate {
        merge_delegated_continue(&mut result, crate::scope::delegate_continue(&common, &run));
    }
    finish_continue(result, delegated)
}

fn merge_delegated_continue(
    result: &mut ContinueResult,
    delegated: Result<ContinueResult, (String, u8)>,
) {
    match delegated {
        Ok(next) => {
            result.outcome = next.outcome;
            result.appended.extend(next.appended);
            result.collected.extend(next.collected);
        }
        Err(error) => result.outcome = Err(error),
    }
}

fn interrupted_or_partial_report(collected: &[Value], appended: Option<&[u64]>) -> Option<String> {
    let mut report = Map::new();
    if !collected.is_empty() {
        report.insert("collected".into(), json!(collected));
    }
    if let Some(appended) = appended.filter(|seqs| !seqs.is_empty()) {
        report.insert("appended".into(), json!(appended));
    }
    (!report.is_empty()).then(|| line(&report))
}

pub fn continue_cmd(opts: &ContinueOpts) -> Outcome {
    finish_continue(run_continue(opts, None).0, false)
}

fn run_continue(
    opts: &ContinueOpts,
    resumed: Option<&Path>,
) -> (ContinueResult, Option<(PathBuf, String)>) {
    let appends = Arc::new(Mutex::new(Vec::new()));
    let mut progress = ContinueProgress::default();
    let outcome = continue_run(opts, resumed, &mut progress, &appends);
    let appended = std::mem::take(&mut *appends.lock().expect("append report lock"));
    let delegate = progress.delegate.get().then_some(progress.target).flatten();
    (
        ContinueResult {
            outcome,
            appended,
            collected: progress.collected,
        },
        delegate,
    )
}

fn finish_continue(result: ContinueResult, delegated: bool) -> Outcome {
    let ContinueResult {
        outcome,
        appended,
        collected,
    } = result;
    let appended = delegated.then_some(appended);
    match outcome {
        Ok(outcome) => Ok(with_continue_results(outcome, appended, collected)),
        Err(error) => {
            if let Some(body) = interrupted_or_partial_report(&collected, appended.as_deref()) {
                let mut out = io::stdout().lock();
                if io::Write::write_all(&mut out, body.as_bytes())
                    .and_then(|()| io::Write::flush(&mut out))
                    .is_err()
                {
                    eprintln!("af: could not write the continue report to stdout");
                }
            }
            Err(error)
        }
    }
}

fn with_continue_results(
    (text, code): (String, u8),
    appended: Option<Vec<u64>>,
    collected: Vec<Value>,
) -> (String, u8) {
    if appended.is_none() && collected.is_empty() {
        return (text, code);
    }
    let (first, rest) = text.split_once('\n').unwrap_or((text.as_str(), ""));
    let Ok(mut report) = serde_json::from_str::<Value>(first) else {
        return (text, code);
    };
    let Some(map) = report.as_object_mut() else {
        return (text, code);
    };
    if let Some(appended) = appended {
        map.insert("appended".into(), json!(appended));
    }
    if !collected.is_empty() {
        map.insert("collected".into(), Value::Array(collected));
    }
    (format!("{}{rest}", line(&report)), code)
}

fn continue_may_run_controller_jobs(opts: &ContinueOpts, read: &af_core::Read) -> bool {
    !opts.observe_only
        && !opts.take_over
        && read.error.is_none()
        && !runsel::ended(&read.ledger.records)
}

fn continue_preflight(
    w: &Where,
    opts: &ContinueOpts,
    run: &str,
    records: &[Record],
    live_path: Option<&Path>,
    read_attempt: Option<&(String, u64)>,
) -> Result<bool, (String, u8)> {
    if let Some(path) = live_path {
        observe_continue_worktree(&w.common, &w.leader, run, path, records)?;
    }
    let has_done = records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunDone(_)));
    crate::leader_ff::reconcile_pending_for_run(&w.common, run, has_done)
        .map_err(|e| (format!("leader_ff recovery failed: {e}"), 1))?;
    // A start that died after its commit point left its journal: the run's
    // own `continue` closes it under the run lock (§6 3차 리뷰).
    if crate::journal::exists(&w.common, run) {
        crate::journal::close_committed(&w.common, run)
            .map_err(|e| (format!("cannot close the start journal: {e}"), 1))?;
    }
    if opts.take_over && latest_attempt(records).as_ref() != read_attempt {
        // Another take-over rotated first (§6 v2.10.11): one rotation per race.
        return Err((
            format!(
                "run {run}: another call already took over (attempt {}) — nothing was written; \
                 `af status --run {run}` shows the current attempt",
                latest_attempt(records).map_or(0, |(_, a)| a)
            ),
            2,
        ));
    }
    Ok(has_done)
}

fn kit_record() -> Option<af_install::kitjson::KitRecord> {
    match af_install::self_installation() {
        Some(af_install::kitjson::Installed::Present(k)) => Some(k),
        _ => None,
    }
}

fn continue_run(
    opts: &ContinueOpts,
    resumed: Option<&Path>,
    progress: &mut ContinueProgress,
    appends: &Arc<Mutex<Vec<u64>>>,
) -> Outcome {
    let w = here()?;
    continue_run_in(&w, opts, resumed, progress, appends)
}

fn continue_run_in(
    w: &Where,
    opts: &ContinueOpts,
    resumed: Option<&Path>,
    progress: &mut ContinueProgress,
    appends: &Arc<Mutex<Vec<u64>>>,
) -> Outcome {
    let diag_start = crate::diag::monotonic_ns();
    // Out-of-scope sweep of ALL runs with pending cleanup BEFORE `--command` / target lock (#189 #16).
    if resumed.is_none()
        && (!principal::is_in_scope(Some(&w.common), None)
            || crate::seams::disabled("inleaf_no_sweep"))
    {
        crate::reconcile::sweep_repo_until(
            &w.leader,
            &w.common,
            None,
            std::time::Instant::now() + std::time::Duration::from_secs(2),
        );
    }
    if opts.command.is_some() || opts.resolve_command.is_some() || opts.inspect_action.is_some() {
        return command::run(w, opts);
    }
    let views = runsel::all(&w.leader, &w.common);
    if opts.take_over && opts.select.worktree.is_none() {
        return Err((
            "--take-over takes over one int ws: name it with --worktree int-<run> — nothing was written".to_owned(),
            2,
        ));
    }
    let run = resolve(w, &views, &opts.select, true)?.expect("required");
    let root = w.common.join("agent-flow").join("runs").join(&run);
    if resumed.is_some_and(|expected| expected != root) {
        return Err(("continue target changed during delegated re-exec".into(), 2));
    }
    progress.target = Some((w.common.clone(), run.clone()));
    refuse_foreign(w, &views, &run)?;
    let mut dir = open_run(&w.common, &run)?;
    let mut read = read_records(&dir)?;
    dir.report_appends(appends.clone());
    let is_recovery =
        opts.take_over || opts.approve.is_some() || opts.reject.is_some() || opts.clear_stale_lock;
    let budget = std::cell::RefCell::new(if opts.observe_only {
        crate::attach::WaitBudget::from_deadline(opts.observe_deadline)
    } else if is_recovery && opts.wait_max.is_none() {
        crate::attach::WaitBudget::new(
            crate::attach::resolve_wait_max(None).unwrap_or(crate::attach::WAIT_MAX_DEFAULT_S),
        )
    } else {
        crate::attach::WaitBudget::new(crate::attach::resolve_wait_max(opts.wait_max)?)
    });
    let ledger_approval = (opts.approve.is_some() || opts.reject.is_some())
        && crate::scope::run_uses_delegated_scope(&w.common, &run);
    if resumed.is_none()
        && !ledger_approval
        && !opts.observe_only
        && !opts.take_over
        && read.error.is_none()
        && !runsel::ended(&read.ledger.records)
        && crate::managed::has_collectible(&read.ledger.records)
    {
        let dl = budget.borrow().strict_deadline();
        if !observe_for_managed_bounded(&run, dl)? {
            let principal =
                principal::of_run_scoped(Some(&w.common), Some(&run), &read.ledger.records);
            let ws_name = runsel::integration_ws(&read.ledger.records).map(|w| w.0);
            return lock_held_outcome(&dir, &run, ws_name.as_deref(), principal, &[]);
        }
        crate::seams::fault("continue.before_collect")?;
        if !crate::managed::collect_for_continue_bounded(&run, &mut progress.collected, dl)? {
            let principal =
                principal::of_run_scoped(Some(&w.common), Some(&run), &read.ledger.records);
            let ws_name = runsel::integration_ws(&read.ledger.records).map(|w| w.0);
            return lock_held_outcome(&dir, &run, ws_name.as_deref(), principal, &[]);
        }
        read = read_records(&dir)?;
    }
    if read.error.is_some() {
        // Damage and newer schemas are reported, never written to.
        let decision = af_core::decide_read(&read);
        return Ok((
            line(&json!({"run": run, "decision": decision, "appended": []})),
            crate::exit_code(&decision),
        ));
    }
    if let Some(pinned) = pinned_kit(&read.ledger.records)
        && pinned != VERSION
    {
        return Err((
            format!(
                "run {run} was started by kit {pinned}; this kit is {VERSION} — continue it with the kit \
                 that started it, or `af abort --run {run}` (status, abort and replay run on any kit)"
            ),
            2,
        ));
    }
    if let Err(reason) = crate::judge_rules::judge_rules_compat(&read.ledger.records) {
        return Err((
            format!(
                "run {run}: incompatible judge_rules ({reason}) — status, abort and replay run on any kit"
            ),
            2,
        ));
    }
    if opts.take_over && crate::managed::enabled(&read.ledger.records) {
        return Err((
            "managed attempts are controller-owned; takeover is not supported by the first unit"
                .into(),
            2,
        ));
    }
    let principal = principal::of_run_scoped(Some(&w.common), Some(&run), &read.ledger.records);
    let ctl = ctl(&w.common);
    let ws = runsel::integration_ws(&read.ledger.records);
    // --clear-stale-lock is called from the run's int ws (or with
    // --take-over, which names it), never from the leader or another
    // checkout (§6 v2.10.10).
    if opts.clear_stale_lock && !opts.take_over {
        let here_is_ws = w.location.linked
            && ws
                .as_ref()
                .is_some_and(|(_, path, _, _)| canonical(path) == canonical(&w.location.top));
        if !here_is_ws {
            return Err((
                format!(
                    "--clear-stale-lock runs inside the run's integration workspace{} (or with --take-over) \
                     — nothing was written",
                    ws.as_ref()
                        .map(|(_, p, _, _)| format!(" {}", p.display()))
                        .unwrap_or_default()
                ),
                2,
            ));
        }
    }
    if !opts.observe_only
        && !opts.take_over
        && opts.approve.is_none()
        && opts.reject.is_none()
        && !opts.clear_stale_lock
        && !runsel::ended(&read.ledger.records)
        && let Some(dl) = budget.borrow().strict_deadline()
    {
        let pre_decision = af_core::next::fold(&read.ledger.records).decide();
        match &pre_decision {
            Decision::Verify { sha, stacks }
                if verify::all_in_flight(&w.common, &read.ledger.records, &run, sha, stacks) =>
            {
                let waited = wait_for_verify(&w.common, &dir, &run, sha, &pre_decision, dl)?;
                return waiter_outcome(
                    w,
                    &dir,
                    &run,
                    principal,
                    WaitOutcome {
                        kind: "verify",
                        waited,
                        waited_s: budget.borrow().elapsed_s(),
                        appended: &[],
                    },
                );
            }
            Decision::Review
                if verify::read_root(Some(&w.common), &read.ledger.records, &run)
                    .and_then(|root| crate::review::live_owner(&root))
                    .is_some() =>
            {
                let waited = wait_for_review(&w.common, &dir, &run, &pre_decision, dl)?;
                return waiter_outcome(
                    w,
                    &dir,
                    &run,
                    principal,
                    WaitOutcome {
                        kind: "review",
                        waited,
                        waited_s: budget.borrow().elapsed_s(),
                        appended: &[],
                    },
                );
            }
            _ => {}
        }
    }
    let wanted = !observe::observations(&read.ledger.records).is_empty()
        && !runsel::ended(&read.ledger.records);
    let mut tail = read.ledger.tail_hash().to_owned();
    let mut measured = measure_leader(w, ctl.as_ref(), wanted);
    let mut rounds = 1;
    let read_attempt = latest_attempt(&read.ledger.records);
    if continue_fault("delay_before_lock") {
        std::thread::sleep(std::time::Duration::from_millis(1500));
    }
    let lock = loop {
        let lock = if let Some(dl) = budget.borrow_mut().next_lock_deadline() {
            match dir.try_lock_until(dl) {
                Ok(lock) => lock,
                Err(e) if e.kind() == io::ErrorKind::Interrupted || af_sandbox::interrupted() => {
                    return Err(("interrupted; nothing was recorded".into(), 130));
                }
                Err(e) if e.kind() == io::ErrorKind::TimedOut => {
                    if opts.observe_only {
                        return Err((OBSERVE_LOCK_HELD.to_owned(), 2));
                    }
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &[]);
                }
                Err(e) => return Err((format!("run lock: {e}"), 1)),
            }
        } else {
            crate::scope::acquire_run_lock(&dir, &run)?
        };
        let now = read_records(&dir)?;
        let now_tail = now.ledger.tail_hash().to_owned();
        let moved = now_tail != tail || continue_fault("contended");
        if !wanted || now.error.is_some() || !moved {
            break lock;
        }
        if budget
            .borrow()
            .strict_deadline()
            .is_some_and(|dl| std::time::Instant::now() >= dl)
        {
            drop(lock);
            if opts.observe_only {
                return Err((OBSERVE_LOCK_HELD.to_owned(), 2));
            }
            let ws_name = ws.as_ref().map(|w| w.0.as_str());
            return lock_held_outcome(&dir, &run, ws_name, principal, &[]);
        }
        if rounds == OBSERVE_ROUNDS {
            return Err((
                format!(
                    "run {run}: the ledger kept changing while the leader was observed ({OBSERVE_ROUNDS} rounds) \
                     — nothing was written; run the command again"
                ),
                1,
            ));
        }
        drop(lock);
        tail = now_tail;
        measured = measure_leader(w, ctl.as_ref(), wanted);
        rounds += 1;
    };
    crate::seams::fault("continue.locked")?;
    let mut wr = Writer {
        dir: &dir,
        lock: Some(lock),
        commit_gate: None,
        run: run.clone(),
        records: Vec::new(),
        appended: Vec::new(),
        post_rename_pending: false,
    };
    // CONTRACTS.md §6.5: if abort.intent is present under run.lock, never proceed.
    // Out-of-scope callers resolve scope strictly under lock and promote; in-scope refuse directly.
    crate::scope::check_intent_under_lock(&dir, &w.common, &run, wr.lock())?;
    wr.reload()?;
    let ended = runsel::ended(&wr.records);
    let ws = runsel::integration_ws(&wr.records);
    let live_path = ws
        .as_ref()
        .filter(|(_, _, live, _)| *live && !ended)
        .map(|(_, path, _, _)| path.as_path());
    let has_done =
        continue_preflight(w, opts, &run, &wr.records, live_path, read_attempt.as_ref())?;
    let mut observed = Map::new();
    if scope::ledger_is_paused(&wr.records) {
        return Err((format!("run_not_live: run {run} is paused"), 2));
    }
    crate::scope::check_not_held(&w.common, &run)?;
    if ended {
        let released = if !principal::is_in_scope(Some(&w.common), Some(&run)) {
            claim::release(&w.leader, &run)
                .map_err(|e| (format!("cannot release the claim: {e}"), 1))?
        } else {
            false
        };
        if !has_done {
            return Err((format!("run_not_live: run {run} is aborted"), 2));
        }
        let decision = af_core::decide_read(&read_records(&dir)?);
        return Ok((
            line(
                &json!({"run": run, "decision": decision, "appended": wr.appended, "claim_released": released}),
            ),
            crate::exit_code(&decision),
        ));
    }

    // The int ws and its claim (D-M16: the claim is the ledger's projection;
    // the checkout identity is the one `ws.allocated` recorded).
    let ws_state = live_path
        .map(|path| observe_continue_worktree(&w.common, &w.leader, &run, path, &wr.records))
        .transpose()?;
    if let (Some((name, path, true, seq)), Some(observation)) = (ws.as_ref(), ws_state.as_ref()) {
        let (state, change) = observation.state_and_record_change(&wr.records, name);
        if let Some(change) = change {
            wr.push(change)?;
        }
        observed.insert("ws".into(), json!(state));
        if observation.recreate_claim(&w.common, &w.leader, &run, name, path, *seq)? {
            observed.insert("claim".into(), json!("recreated"));
        }
    }

    // The int ws tree (§9 evidence.tree): controller-computed changed paths.
    if let (Some((_, path, true, _)), Some(ctl)) = (ws.as_ref(), ctl.as_ref())
        && observed.get("ws") == Some(&json!(WsState::Present))
    {
        let tree = if crate::managed::enabled(&wr.records) {
            crate::managed::observe_tree(
                ctl,
                &dir,
                wr.lock.as_ref().expect("held"),
                &root,
                path,
                &wr.records,
            )
        } else {
            verify::observe_tree(ctl, path, &wr.records)
        };
        match tree {
            Ok(Some(tree)) => {
                if verify::tree_is_new(&wr.records, &tree) {
                    wr.push(rec("evidence.tree", tree, None, None))?;
                    observed.insert("tree".into(), json!("recorded"));
                } else {
                    observed.insert("tree".into(), json!("unchanged"));
                }
            }
            Ok(None) => {
                observed.insert("tree".into(), json!("none"));
            }
            Err(_) if crate::managed::enabled(&wr.records) => {
                return Err(("managed integration observation unavailable; no launch or result progression; generation preserved".into(), 2));
            }
            Err(_) => {
                observed.insert("tree".into(), json!("unmeasured"));
            }
        }
    }

    // The int ws SPEC artifact (R11 D-R16): `spec.observed` on change only.
    if let Some((_, path, true, _)) = ws.as_ref()
        && observed.get("ws") == Some(&json!(WsState::Present))
    {
        let spec = crate::recorder::observe_spec(path, &wr.records);
        let recorded = spec.is_some();
        if let Some(payload) = spec {
            wr.push(rec("spec.observed", payload, None, None))?;
        }
        if af_core::specdelta::latest_observed(&wr.records).is_some() || recorded {
            observed.insert(
                "spec".into(),
                json!(if recorded { "recorded" } else { "unchanged" }),
            );
        }
    }

    // --clear-stale-lock preconditions: a refusal writes nothing more.
    let mut clear: Option<StaleLock> = None;
    if opts.clear_stale_lock {
        let (
            Some((_, ws_path, true, _)),
            Some(WorktreeObservation::Exact(reg) | WorktreeObservation::LegacyClaim(reg)),
        ) = (ws.as_ref(), ws_state.as_ref())
        else {
            return Err((format!("run {run} has no live integration workspace"), 2));
        };
        let Some(min) = stale_lock_min_age(&wr.records) else {
            return Err((
                format!(
                    "run {run} pins no policy.stale_lock_min_age_s: --clear-stale-lock is off for it"
                ),
                2,
            ));
        };
        clear = stale_lock(w, reg, ws_path, min)?;
    }

    // The bundle copy (#224): a ledger fact on change (v2.10.10).
    if let Some(pinned) = bundle_digest(&wr.records) {
        let (state, digest) = bundle_now(&dir, &pinned, &wr.records);
        if state != latest_bundle_state(&wr.records) {
            wr.push(rec(
                "bundle.observed",
                json!({"state": state, "digest": digest}),
                None,
                None,
            ))?;
        }
        observed.insert("bundle".into(), json!(state));
    }

    // The leader's three axes; an unanswered git is a ledger fact (#111).
    let was_unmeasured = leader_unmeasured(&wr.records);
    let mut unmeasured: Option<UnmeasuredReason> = None;
    match &measured {
        None => {
            observed.insert("leader".into(), json!("none"));
        }
        Some(Err((reason, _))) => unmeasured = Some(*reason),
        Some(Ok(m)) => {
            let ctl = ctl.as_ref().expect("measured with the pinned git");
            let latest = observe::observations(&wr.records).last().copied().cloned();
            let accepted = observe::accepted(&w.common, &wr.records);
            let branch = ws.as_ref().map(|_| {
                wr.records
                    .iter()
                    .rev()
                    .find_map(|r| match &r.payload {
                        Payload::WsAllocated(a) => Some(a.branch.clone()),
                        _ => None,
                    })
                    .unwrap_or_default()
            });
            let drift = match &accepted {
                Some(accepted) => observe::head_drift(
                    accepted,
                    &m.snapshot,
                    &w.leader,
                    &w.common,
                    ctl,
                    branch.as_deref(),
                    &base_oid(&wr.records),
                ),
                None => Ok(None),
            };
            match drift {
                Err(_) => unmeasured = Some(UnmeasuredReason::GitFailed),
                Ok(drift) => {
                    if was_unmeasured || observe::differs(latest.as_ref(), m, drift) {
                        let n = observe::observations(&wr.records).len() as u64 + 1;
                        let old = latest
                            .as_ref()
                            .map_or_else(String::new, |l| l.head.new.clone());
                        wr.push(rec(
                            "leader.observed",
                            observe::payload(n, &old, m, drift),
                            None,
                            None,
                        ))?;
                        observed.insert("leader".into(), json!("recorded"));
                    } else {
                        observed.insert("leader".into(), json!("unchanged"));
                    }
                }
            }
        }
    }
    if let Some(reason) = unmeasured {
        if !was_unmeasured {
            wr.push(rec(
                "leader.unmeasured",
                json!({"reason": reason}),
                None,
                None,
            ))?;
        }
        observed.insert("leader".into(), json!("unmeasured"));
    }

    // --clear-stale-lock (v2.10 high 10): one file, under the ledger lock.
    if let Some(stale) = clear {
        stale.remove()?;
        let attempt = latest_attempt(&wr.records).map_or(0, |(_, a)| a);
        let name = ws.as_ref().map(|w| w.0.clone()).unwrap_or_default();
        wr.push(rec(
            "ws.lock_cleared",
            json!({"ws": name, "path": stale.rel, "mtime": stale.mtime, "age_s": stale.age, "attempt": attempt}),
            None,
            None,
        ))?;
    }

    let ws_live = ws
        .as_ref()
        .filter(|(_, _, live, _)| *live)
        .map(|(_, p, _, _)| p.clone())
        .filter(|_| observed.get("ws") == Some(&json!(WsState::Present)));
    let run_root = w.common.join("agent-flow").join("runs").join(&run);
    let mut collector_diag = Vec::new();
    // Collect the existing attempt before approval and any rotation (§35 4):
    // a refused token must never rotate or execute the next action.
    // The collect half (§16.2 cost confirmation, G-P16 handoff checkpoints).
    if let Err(err) = crate::interp::collect_with_diag(
        &mut wr,
        &run_root,
        ws_live.as_deref(),
        &mut observed,
        Some(&mut collector_diag),
    ) {
        wr.release();
        crate::diag::emit_collector_events(
            &w.common,
            kit_record().as_ref(),
            collector_diag,
            crate::diag::monotonic_ns().saturating_sub(diag_start),
        );
        return Err(err);
    }
    // Reviewer calls whose job died before their result (§14.1, §32.x PR 15).
    crate::review::end_budget_orphans(
        &dir,
        &w.common,
        wr.lock(),
        &wr.records,
        &run,
        "continue or abort",
        false,
    )?;
    let orphans = crate::review::orphaned_calls(&w.common, &wr.records, &run);
    if !orphans.is_empty() {
        observed.insert("orphaned_calls".into(), json!(orphans.len()));
    }
    for call in orphans {
        wr.push(call)?;
    }

    // Every block is the ledger's (INV-1·2): `replay` decides the same.
    let decide = |records: &[Record]| af_core::next::fold(records).decide();
    let mut decision = decide(&wr.records);
    if let Some(limit) = project::budget_enforcement(&wr.records) {
        observed.insert("controller_launch_admission".into(), limit);
    }
    let mut approval_refused = false;
    let mut refusal: Option<&str> = None;
    let cap_due = af_core::next::fold(&wr.records).revision_ack_due();
    // A figure-out report waiting for a person (proposal figure-out-graph
    // §3.4): the token names the run, the node and the digest of exactly
    // the displayed report; only a human decides (`authorized_by_allowed:
    // [human]`, the harness never answers, a CI run is blocked before this).
    let display_due = af_core::next::fold(&wr.records).approval_due();
    let decided = opts
        .approve
        .as_ref()
        .map(|t| ("approve", t))
        .or_else(|| opts.reject.as_ref().map(|t| ("reject", t)));
    let display_ok = |due: &af_core::next::ApprovalDue, token: &str| {
        principal == Principal::Human
            && secret(&dir).is_some_and(|s| {
                af_core::token::display_matches(&s, &run, &due.node, &due.sha256, token)
            })
    };
    if let (Some((verb, token)), Some(due)) = (decided, display_due.as_ref())
        && (verb == "reject" || cap_due.is_none())
    {
        let text = opts.text.as_deref();
        let text_bad = text.is_some_and(|t| {
            t.trim().is_empty()
                || t.len() > REJECT_TEXT_MAX
                || af_core::secret::secret_shaped(t).is_some()
        });
        if !display_ok(due, token) {
            approval_refused = true;
        } else if text_bad {
            approval_refused = true;
            refusal = Some(
                "af: the reject reason is empty, longer than 512 bytes or secret-shaped (refused; nothing was recorded)\n",
            );
        } else {
            let mut payload = json!({
                "decision": verb, "node_invocation": due.invocation, "display_sha256": due.sha256,
                "authorized_by": principal.authorized_by(),
                "recorded_by": principal::recorded_by_agent(),
            });
            if let Some(text) = text {
                // The reason is kept outside the ledger by digest (§3.4).
                let digest = af_core::ledger::sha256_hex(text.as_bytes());
                crate::interp::Ledger::write(
                    &wr,
                    "render",
                    &af_core::render::reason_copy_name(&digest),
                    text.as_bytes(),
                )?;
                payload["text_sha256"] = json!(digest);
            }
            wr.push(rec("approval.findings", payload, None, None))?;
        }
    } else if opts.reject.is_some() {
        // A reject answers a displayed report only.
        approval_refused = true;
    } else if let (Some(token), Some((count, digest))) = (&opts.approve, cap_due) {
        // A revision cap with acks left (§10.2, R11 D-R3): the token names
        // this run, this revision count and the latest delta; a person (or
        // the scenario harness) approves, never CI.
        let valid = matches!(principal, Principal::Human | Principal::Harness)
            && secret(&dir).is_some_and(|s| {
                af_core::token::revision_cap_matches(&s, &run, count, &digest, token)
            });
        if valid {
            wr.push(rec(
                "approval.revision_cap_ack",
                json!({"authorized_by": principal.authorized_by(),
                       "recorded_by": principal::recorded_by_agent(),
                       "revision_count": count, "delta_digest": digest}),
                None,
                None,
            ))?;
        } else {
            approval_refused = true;
        }
    } else if let Some(token) = &opts.approve {
        // The token approves exactly the recorded report it was issued for,
        // only while that report blocks, only for a human principal (§5·§7.2).
        let report = project::latest_report(&wr.records);
        let valid = decision == Decision::Blocked(Blocked::LeaderStatusDrift)
            && principal == Principal::Human
            && report.as_ref().is_some_and(|(_, digest)| {
                secret(&dir)
                    .is_some_and(|s| af_core::token::approval_matches(&s, &run, digest, token))
            });
        match report {
            Some((seq, digest)) if valid => {
                wr.push(rec(
                    "approval.leader_drift_ack",
                    json!({"authorized_by": principal.authorized_by(),
                           "recorded_by": principal::recorded_by_agent(),
                           "observation_seq": seq, "report_digest": digest}),
                    None,
                    None,
                ))?;
            }
            _ => approval_refused = true,
        }
    }
    // --take-over (U1): the attempt rotation is the single commit point.
    // CONTRACTS.md §5.3 & #129 M6: match `--command` Action::Takeover — never allow Worker/in-scope!
    if opts.take_over
        && (principal == Principal::Worker || principal::is_in_scope(Some(&w.common), Some(&run)))
    {
        return Err((
            "takeover cannot be executed from inside an execution scope".to_owned(),
            2,
        ));
    }
    let mut takeover_line = None;
    if opts.take_over && !approval_refused {
        let (task, attempt) = latest_attempt(&wr.records).unwrap_or(("t1".to_owned(), 0));
        let next = attempt + 1;
        let nonce = start::nonce().map_err(|e| (format!("random: {e}"), 1))?;
        let mut payload = json!({
            "task": task, "attempt": next, "nonce": nonce, "cause": "takeover",
            "principal": principal.kind(), "recorded_by": principal::recorded_by_agent(),
        });
        if attempt > 0 {
            payload["supersedes_attempt"] = json!(attempt);
        }
        let call_payload = start::host_cost_call(next).map_err(|e| (format!("random: {e}"), 1))?;
        wr.push(rec("attempt.reserved", payload, Some(&task), Some(next)))?;
        wr.push(rec("cost.call", call_payload, Some(&task), Some(next)))?;
        takeover_line = Some(format!(
            "{next}:{}",
            af_core::ledger::sha256_hex(nonce.as_bytes())
        ));
        if let Err(err) = crate::interp::collect_with_diag(
            &mut wr,
            &run_root,
            ws_live.as_deref(),
            &mut observed,
            Some(&mut collector_diag),
        ) {
            wr.release();
            crate::diag::emit_collector_events(
                &w.common,
                kit_record().as_ref(),
                collector_diag,
                crate::diag::monotonic_ns().saturating_sub(diag_start),
            );
            return Err(err);
        }
    }

    // The interpreter's effects (§6 continue 전체): edges, the host
    // attempt, render, done — until it needs a verify, a reviewer or a person.
    // A take-over is the attempt rotation only: no advance (§6 U1 "전진 0").
    let mut driven = if opts.take_over || approval_refused || opts.observe_only {
        crate::interp::Driven::default()
    } else {
        crate::interp::advance(&mut wr, &dir, &root, &run)?
    };
    decision = decide(&wr.records);
    let check_delegated_interrupt = || -> Result<(), (String, u8)> {
        if resumed.is_some() && af_sandbox::interrupted() {
            Err(("interrupted; delegated continue stopped".into(), 130))
        } else {
            Ok(())
        }
    };
    let run_controller_jobs =
        !(ledger_approval || approval_refused) && continue_may_run_controller_jobs(opts, &read);
    // A fan-out (proposal parallel-fanout §3.2·§3.3): each branch's task
    // verify, one at a time under the run's verify lock, then — after the
    // join — the controller integration in `task_id` order.
    if run_controller_jobs && crate::managed::parallel(&wr.records) {
        let mut ran_jobs: Vec<(String, u64, String)> = Vec::new();
        for _ in 0..16 {
            check_delegated_interrupt()?;
            let reevaluate = matches!(
                &decision,
                Decision::Verify { .. }
                    | Decision::Blocked(
                        Blocked::GateUnavailable
                            | Blocked::VerifyInvalid
                            | Blocked::RepoMetadataTampered
                    )
            ) || matches!(&decision, Decision::Blocked(Blocked::GraphDeclared { node, key })
                if key == "error" && af_core::graph::instance_path(node).is_some());
            let job = af_core::next::task_verify_job(&wr.records)
                .filter(|_| reevaluate)
                .filter(|(t, a, s, _)| !ran_jobs.contains(&(t.clone(), *a, s.clone())));
            if let Some((task, attempt, sha, stacks)) = job {
                let (Some(ctl), Some(Installed::Present(record))) =
                    (ctl.as_ref(), af_install::self_installation())
                else {
                    observed.insert("task_verify".into(), json!("control_unavailable"));
                    break;
                };
                wr.release();
                let mut protect: Vec<PathBuf> = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .into_iter()
                    .collect();
                protect.push(w.leader.clone());
                if let Some((_, path, _, _)) = &ws {
                    protect.push(path.clone());
                }
                let cx = verify::Context {
                    dir: &dir,
                    run: &run,
                    leader: &w.leader,
                    common: &w.common,
                    ctl,
                    record: &record,
                    delegate: &progress.delegate,
                    protect,
                    wait_budget: Some(&budget),
                };
                let ran = verify::task(&cx, &task, attempt, &sha, &stacks)?;
                wr.appended.extend(&ran.appended);
                check_delegated_interrupt()?;
                if ran.timed_out || !wr.acquire_with_budget(&budget)? {
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &wr.appended);
                }
                observed.insert("task_verify".into(), json!("ran"));
                ran_jobs.push((task, attempt, sha));
            } else if decision == Decision::Merge {
                // The controller's SPEC commit at a spec node a revision
                // re-entered (proposal §10.3 decision 4), or the integration.
                let spec = af_core::next::fold(&wr.records).spec_commit_job().is_some();
                let what = if spec { "spec_commit" } else { "integrate" };
                let (Some(ctl), Some((_, path, true, _))) = (ctl.as_ref(), ws.as_ref()) else {
                    observed.insert(what.into(), json!("control_unavailable"));
                    break;
                };
                let cx = crate::integrate::Cx {
                    ctl,
                    common: &w.common,
                    root: &root,
                    dir: &dir,
                    lock: wr.lock(),
                    run: &run,
                    ws: path,
                };
                let ran = if spec {
                    crate::integrate::spec_commit(&cx)?
                } else {
                    crate::integrate::run(&cx)?
                };
                wr.appended.extend(&ran.appended);
                wr.reload()?;
                observed.insert(what.into(), json!(ran.outcome));
                if matches!(ran.outcome, "int_moved" | "spec_pending" | "none") {
                    break;
                }
            } else {
                break;
            }
            let more = crate::interp::advance(&mut wr, &dir, &root, &run)?;
            merge_more(&mut driven, more);
            decision = decide(&wr.records);
        }
    }
    // A branch generation a SPEC revision replaced and that still runs
    // (proposal parallel-fanout §10.3 decision 2): `attempt.cancelled` first,
    // then the stop request to its original supervisor, which ends the
    // process group and records the stop receipt; the task's new attempt
    // waits for that receipt (INV-4). Asked again by every `continue` until
    // the receipt is recorded.
    if run_controller_jobs && crate::managed::parallel(&wr.records) {
        let due = af_core::next::fold(&wr.records).cancel_due();
        if !due.is_empty() {
            let principal = principal::of_run_scoped(Some(&w.common), Some(&run), &wr.records);
            for (task, n) in &due {
                let recorded = wr.records.iter().any(|r| {
                    matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == *task && c.attempt == *n)
                });
                if !recorded {
                    wr.push(rec(
                        "attempt.cancelled",
                        json!({"task": task, "attempt": n, "authorized_by": principal.authorized_by()}),
                        Some(task.as_str()),
                        Some(*n),
                    ))?;
                }
            }
            dir.confirm_durable(wr.lock())
                .map_err(|e| (format!("cannot confirm the cancel: {e}"), 1))?;
            let requested: Vec<String> = due
                .iter()
                .map(|(task, n)| {
                    let sent = crate::managed::stop_replaced(&wr.records, task, *n);
                    format!(
                        "{task}:a{n}:{}",
                        if sent { "stop_requested" } else { "unsent" }
                    )
                })
                .collect();
            observed.insert("cancelled".into(), json!(requested));
            decision = decide(&wr.records);
        }
    }
    // The controller findings probe (proposal figure-out-graph §3.1): the
    // wait at a `findings` invocation without a bound `evidence.findings` —
    // judge the latest tree and the report blob at it, record one, advance.
    let findings_job = if opts.take_over || approval_refused || opts.observe_only {
        None
    } else {
        af_core::next::findings_job(&wr.records)
    };
    if let Some(invocation) = findings_job {
        match (ctl.as_ref(), ws_live.as_deref()) {
            (Some(ctl), Some(path)) => {
                let outcome = crate::findings::probe(&mut wr, ctl, path, &invocation)?;
                observed.insert("findings".into(), json!(outcome));
                let more = crate::interp::advance(&mut wr, &dir, &root, &run)?;
                driven.edges += more.edges;
                if more.render.is_some() || more.render_blocked.is_some() {
                    driven.render = more.render;
                    driven.render_blocked = more.render_blocked;
                }
                if more.leader_ff.is_some() {
                    driven.leader_ff = more.leader_ff;
                }
                decision = decide(&wr.records);
            }
            _ => {
                observed.insert("findings".into(), json!("control_unavailable"));
            }
        }
    }
    // The controller RED/GREEN probe (proposal bugfix-evidence-graph §3.2):
    // the wait at a `test_first` invocation without a bound
    // `evidence.test_first` — verify the base, the RED candidates and HEAD
    // on the verify job's path, record one, and advance on it. The refactor
    // contract probe (proposal refactor-contract-graph §3.2) is the same
    // wait at a `contract` invocation: the base and HEAD, one
    // `evidence.contract`.
    let probe_job = if !run_controller_jobs {
        None
    } else {
        af_core::next::test_first_job(&wr.records)
            .map(|(i, h)| ("test_first", i, h))
            .or_else(|| af_core::next::contract_job(&wr.records).map(|(i, h)| ("contract", i, h)))
    };
    if let Some((probe_kind, invocation, head)) = probe_job {
        check_delegated_interrupt()?;
        match (ctl.as_ref(), af_install::self_installation()) {
            (Some(ctl), Some(Installed::Present(record))) => {
                wr.release();
                let mut protect: Vec<PathBuf> = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .into_iter()
                    .collect();
                protect.push(w.leader.clone());
                if let Some((_, path, _, _)) = &ws {
                    protect.push(path.clone());
                }
                let cx = verify::Context {
                    dir: &dir,
                    run: &run,
                    leader: &w.leader,
                    common: &w.common,
                    ctl,
                    record: &record,
                    delegate: &progress.delegate,
                    protect,
                    wait_budget: Some(&budget),
                };
                let probed = if probe_kind == "contract" {
                    crate::contract::probe(&cx, &invocation, &head)
                        .map(|p| (p.appended, p.outcome, p.recorded, p.timed_out))
                } else {
                    crate::test_first::probe(&cx, &invocation, &head)
                        .map(|p| (p.appended, p.outcome, p.recorded, p.timed_out))
                };
                let (appended, outcome, recorded, timed_out) = probed?;
                wr.appended.extend(&appended);
                check_delegated_interrupt()?;
                if timed_out || !wr.acquire_with_budget(&budget)? {
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &wr.appended);
                }
                observed.insert(probe_kind.into(), json!(outcome));
                if recorded {
                    let more = crate::interp::advance(&mut wr, &dir, &root, &run)?;
                    driven.edges += more.edges;
                    if more.render.is_some() || more.render_blocked.is_some() {
                        driven.render = more.render;
                        driven.render_blocked = more.render_blocked;
                    }
                    if more.leader_ff.is_some() {
                        driven.leader_ff = more.leader_ff;
                    }
                }
                decision = decide(&wr.records);
            }
            _ => {
                observed.insert(probe_kind.into(), json!("control_unavailable"));
            }
        }
    }
    let mut verify_block = false;
    // A blocked verify outcome the ledger already records: re-running it
    // with the same outcome is the same blocked episode (§6: the same
    // Decision repeated is not re-recorded), although the re-run's
    // pre-record briefly reads as `verify` in the column.
    let standing = decision.is_blocked()
        && !af_core::needs_blocked_record(&wr.records, &af_core::column(&wr.records), &decision);
    let before_verify = decision.clone();
    // The controller verify (§9): a `verify` Decision, or a verify outcome
    // that blocks and is re-evaluated by re-running (§6 재평가형).
    let reevaluate = matches!(
        &decision,
        Decision::Verify { .. }
            | Decision::Blocked(
                Blocked::GateUnavailable | Blocked::VerifyInvalid | Blocked::RepoMetadataTampered
            )
    ) || af_core::next::verify_error_blocked(&wr.records, &decision);
    let job = if reevaluate && run_controller_jobs {
        af_core::next::verify_job(&wr.records)
    } else {
        None
    };
    if let Some((sha, stacks)) = job {
        check_delegated_interrupt()?;
        match (ctl.as_ref(), af_install::self_installation()) {
            (Some(ctl), Some(Installed::Present(record))) => {
                wr.release();
                let mut protect: Vec<PathBuf> = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .into_iter()
                    .collect();
                protect.push(w.leader.clone());
                if let Some((_, path, _, _)) = &ws {
                    protect.push(path.clone());
                }
                let cx = verify::Context {
                    dir: &dir,
                    run: &run,
                    leader: &w.leader,
                    common: &w.common,
                    ctl,
                    record: &record,
                    delegate: &progress.delegate,
                    protect,
                    wait_budget: Some(&budget),
                };
                let ran = verify::run(&cx, &sha, &stacks)?;
                wr.appended.extend(&ran.appended);
                check_delegated_interrupt()?;
                if ran.timed_out {
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &wr.appended);
                }
                if ran.busy
                    && !budget.borrow().launched()
                    && let Some(dl) = budget.borrow().strict_deadline()
                {
                    let waited = wait_for_verify(&w.common, &dir, &run, &sha, &before_verify, dl)?;
                    return waiter_outcome(
                        w,
                        &dir,
                        &run,
                        principal,
                        WaitOutcome {
                            kind: "verify",
                            waited,
                            waited_s: budget.borrow().elapsed_s(),
                            appended: &wr.appended,
                        },
                    );
                }
                if !wr.acquire_with_budget(&budget)? {
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &wr.appended);
                }
                if ran.cleanup_failed {
                    observed.insert("verify_cleanup".into(), json!("failed"));
                }
                if ran.bundle_ok {
                    observed.insert("verify".into(), json!("ran"));
                    let more = crate::interp::advance(&mut wr, &dir, &root, &run)?;
                    driven.edges += more.edges;
                    if more.render.is_some() || more.render_blocked.is_some() {
                        driven.render = more.render;
                        driven.render_blocked = more.render_blocked;
                    }
                    if more.leader_ff.is_some() {
                        driven.leader_ff = more.leader_ff;
                    }
                    decision = decide(&wr.records);
                } else {
                    // A profile copy broke between the observation and the
                    // job (the next observation records it as a fact).
                    observed.insert("verify".into(), json!("profile_copy_invalid"));
                    verify_block = true;
                    decision = Decision::Blocked(Blocked::BundleInvalid);
                }
            }
            _ => {
                // No installation or pinned git: never a silent skip (§9 v2.10.13).
                for record in verify::control_unavailable(&sha, &stacks) {
                    wr.push(record)?;
                }
                observed.insert("verify".into(), json!("control_unavailable"));
                decision = decide(&wr.records);
            }
        }
    }
    // The controller review (§9 multi_review, PR 12): a `review` Decision, or
    // `blocked(review_unavailable)` re-evaluated by reviewing again.
    let standing_review = decision == Decision::Blocked(Blocked::ReviewUnavailable)
        && !af_core::needs_blocked_record(&wr.records, &af_core::column(&wr.records), &decision);
    let before_review = decision.clone();
    // A reviewer outage (§32.x PR 15): respawn once its backoff has passed
    // (the clock is read here, in the observation step — never by `next()`).
    let respawn = match &decision {
        Decision::Blocked(Blocked::ProviderUnavailable {
            exhausted: false,
            retry_after,
            ..
        }) if !opts.take_over => {
            let now = i64::try_from(now_secs()).unwrap_or(i64::MAX);
            match crate::review::retry_due(&wr.records, *retry_after, now) {
                Some(Ok(())) => true,
                Some(Err(due)) => {
                    observed.insert("review".into(), json!("backoff"));
                    observed.insert(
                        "retry_at".into(),
                        json!(crate::rfc3339(u64::try_from(due).unwrap_or(0))),
                    );
                    false
                }
                None => false,
            }
        }
        _ => false,
    };
    let review_job = if run_controller_jobs
        && (respawn
            || matches!(
                &decision,
                Decision::Review | Decision::Blocked(Blocked::ReviewUnavailable)
            )) {
        crate::review::job(&wr.records)
    } else {
        None
    };
    if let Some(paths) = target_changed_paths(&wr.records) {
        let selector = ws
            .as_ref()
            .map_or_else(|| format!("--run {run}"), |w| format!("--worktree {}", w.0));
        eprintln!("{}", target_changed_notice(&paths, &selector, &run));
    }
    if let Some((invocation, sha, min)) = review_job {
        check_delegated_interrupt()?;
        match (ctl.as_ref(), af_install::self_installation()) {
            (Some(ctl), Some(Installed::Present(record))) => {
                wr.release();
                let mut protect: Vec<PathBuf> = std::env::var_os("HOME")
                    .map(PathBuf::from)
                    .into_iter()
                    .collect();
                protect.push(w.leader.clone());
                if let Some((_, path, _, _)) = &ws {
                    protect.push(path.clone());
                }
                let cx = verify::Context {
                    dir: &dir,
                    run: &run,
                    leader: &w.leader,
                    common: &w.common,
                    ctl,
                    record: &record,
                    delegate: &progress.delegate,
                    protect,
                    wait_budget: Some(&budget),
                };
                let ran = crate::review::run(&cx, &invocation, &sha, min)?;
                crate::review::budget_pause("after_review_return");
                wr.appended.extend(&ran.appended);
                check_delegated_interrupt()?;
                if ran.timed_out {
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &wr.appended);
                }
                if ran.busy
                    && !budget.borrow().launched()
                    && let Some(dl) = budget.borrow().strict_deadline()
                {
                    let waited = wait_for_review(&w.common, &dir, &run, &before_review, dl)?;
                    return waiter_outcome(
                        w,
                        &dir,
                        &run,
                        principal,
                        WaitOutcome {
                            kind: "review",
                            waited,
                            waited_s: budget.borrow().elapsed_s(),
                            appended: &wr.appended,
                        },
                    );
                }
                if !wr.acquire_with_budget(&budget)? {
                    let ws_name = ws.as_ref().map(|w| w.0.as_str());
                    return lock_held_outcome(&dir, &run, ws_name, principal, &wr.appended);
                }
                // §21 2026-10-29: a reviewer's HOME has no login files; say
                // which provider failed to authenticate and from which env.
                for diagnosis in &ran.diagnoses {
                    if diagnosis.cause == crate::review_unavailable::Cause::NotAuthenticated {
                        eprintln!(
                            "review_auth: the {} reviewer could not authenticate — reviewers run \
                             in an isolated HOME without login files; set {} in the environment \
                             `af continue` runs in",
                            diagnosis.reviewer,
                            af_review::launch::auth_env(&diagnosis.reviewer).join(" or ")
                        );
                    } else {
                        eprintln!("review_unavailable: {}", diagnosis.summary());
                    }
                }
                let seen = if ran.busy {
                    "in_progress"
                } else if ran.deferred {
                    "not_launched"
                } else {
                    "ran"
                };
                observed.insert("review".into(), json!(seen));
                let more = crate::interp::advance(&mut wr, &dir, &root, &run)?;
                driven.edges += more.edges;
                if more.render.is_some() || more.render_blocked.is_some() {
                    driven.render = more.render;
                    driven.render_blocked = more.render_blocked;
                }
                if more.leader_ff.is_some() {
                    driven.leader_ff = more.leader_ff;
                }
                decision = decide(&wr.records);
            }
            _ => {
                observed.insert("review".into(), json!("control_unavailable"));
            }
        }
    }
    let column = af_core::column(&wr.records);
    let repeated = verify_block
        || (standing && decision == before_verify)
        || (standing_review && decision == before_review);
    if !repeated && af_core::needs_blocked_record(&wr.records, &column, &decision) {
        let blocked = match &decision {
            Decision::Blocked(b) => b.clone(),
            _ => unreachable!("blocked"),
        };
        // A branch's block names its task (proposal parallel-fanout §3.7).
        let task = af_core::next::fold(&wr.records).blocked_task();
        wr.push(rec(
            "run.blocked",
            serde_json::to_value(&blocked).expect("serialises"),
            task.as_deref(),
            None,
        ))?;
    }
    if let Some(ff) = driven.leader_ff.take() {
        observed.insert("leader_ff".into(), json!(ff));
    }
    // A recorded render whose copy is not its recorded bytes and cannot be
    // rewritten from the ledger is answered `blocked`, never `render` over a
    // missing or other file. Nothing is appended for it: the ledger already
    // holds the fact, and the next `continue` re-evaluates.
    if decision == Decision::Render
        && let Some(blocked) = driven.render_blocked.take()
    {
        driven.render = None;
        decision = Decision::Blocked(blocked);
    }
    let records = wr.records.clone();
    let appended = wr.appended.clone();
    wr.release();
    let kit = kit_record();
    let elapsed_ns = crate::diag::monotonic_ns().saturating_sub(diag_start);
    if !collector_diag.is_empty() {
        crate::diag::emit_collector_events(&w.common, kit.as_ref(), collector_diag, elapsed_ns);
    }
    let state_diag =
        crate::diag_state::diagnose_run_state(&w.common, &run, None, Some(&decision), None, false);
    crate::diag::emit_state_diagnosis(&w.common, kit.as_ref(), &run, state_diag, elapsed_ns);
    let binding = binding_state(&w.common, &w.leader, &run, &records);
    observed.insert("binding".into(), json!(binding));
    let mut body = json!({
        "run": run,
        "decision": decision,
        "appended": appended,
        "observed": observed,
    });
    // The render goes only to the bound session of the current attempt: a
    // caller presenting that attempt's token (the bind hook hands it to the
    // owner session). The int ws cwd alone is no credential — a second
    // session in the same checkout computes the same Decision without it
    // (#86 D-M13, #232, v2.10.14).
    let token_ok = std::env::var("AF_ATTEMPT_TOKEN").ok().is_some_and(|t| {
        latest_attempt(&wr.records).is_some_and(|(task, _)| {
            crate::render_cmd::token_valid(&dir, &wr.records, &task, t.trim())
        })
    });
    if let Some(render) = driven
        .render
        .filter(|_| decision == Decision::Render && token_ok)
    {
        body["render"] = render;
    }
    let mut out = line(&body);
    if !opts.observe_only {
        if let Some(hint) = rework_hint(&records, &appended, ws.as_ref().map(|w| w.0.as_str())) {
            eprintln!("{hint}");
        }
        for hint in decision_hints(
            &records,
            &decision,
            &observed,
            ws.as_ref().map(|w| w.0.as_str()),
        ) {
            eprintln!("{hint}");
        }
    }
    if let Some((name, _, _, _)) = &ws {
        let token = (principal == Principal::Human)
            .then(|| token_of(&dir, &run, &records))
            .flatten();
        let mut status = project::status_json(&run, name, &records, &decision, token.as_deref());
        mark_verify_running(&w.common, &mut status, &records, &run, &decision);
        out.push_str(&project::v1_lines(&status));
        if !opts.observe_only && binding == "unbound" {
            // §33.8 (2): a session left unbound (no hook, or a wrapped call)
            // is told here too — this needs no hook to reach it. stderr keeps
            // the v1 stdout line set closed (#291).
            eprintln!(
                "binding_hint: unbound — no session is bound to the current attempt of run {run} \
                 (hooks not registered, or the lifecycle command was wrapped in a pipe, redirect \
                 or command list); run `af continue --worktree {name}` as a single direct command"
            );
        }
        // §33.13: what keeps the tree dirty, when the latest observation says so.
        let dirty = records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some(!t.clean),
            _ => None,
        });
        if !opts.observe_only && dirty == Some(true) && crate::managed::enabled(&records) {
            eprintln!(
                "tree_hint: dirty — commit the integration changes, then run af continue again"
            );
        } else if !opts.observe_only
            && dirty == Some(true)
            && let (Some(ctl), Some((_, path, _, _))) = (ctl.as_ref(), ws.as_ref())
            && let Some(hint) = crate::verify::tree_hint(ctl, path)
        {
            eprintln!("{hint}");
        }
        if let Some(t) = takeover_line {
            out.push_str(&format!("binding_takeover: {t}\n"));
        }
    }
    let code = if approval_refused {
        let _ = std::io::Write::write_all(
            &mut std::io::stderr().lock(),
            refusal.unwrap_or(
                "af: the approval token does not approve the current report or revision cap (refused; approval and step execution skipped)\n",
            ).as_bytes(),
        );
        2
    } else {
        crate::exit_code(&decision)
    };
    check_delegated_interrupt()?;
    Ok((out, code))
}

// --- status ------------------------------------------------------------------------------

/// `af status [--run <id>] [--worktree <path>] [--watch [--events
/// [--after-seq <n>]] [--max-events <n>] [--timeout <s>]] | [--summary]`
/// (§32.x feat/1b-observability 1; §6 `status --summary`): each option once;
/// the watch options only with `--watch`, `--after-seq` only with
/// `--events`; `--summary` never with `--watch`.
pub fn parse_status(args: &[&str]) -> Option<StatusOpts> {
    let mut s = Select::default();
    let (mut watch, mut events, mut summary, mut board, mut all) =
        (false, false, false, false, false);
    let mut diagnostics = false;
    let (mut after, mut since, mut max, mut timeout) = (None, None, None, None);
    let mut cursor: Option<String> = None;
    let number = |v: Option<&&str>, lo: u64, hi: u64| -> Option<u64> {
        let v = v?;
        if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        v.parse::<u64>().ok().filter(|n| (lo..=hi).contains(n))
    };
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--all" if !all => all = true,
            "--run" if s.run.is_none() => {
                let id = args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                s.run = Some((*id).to_owned());
                i += 1;
            }
            "--worktree" if s.worktree.is_none() => {
                s.worktree = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            "--watch" if !watch => watch = true,
            "--summary" if !summary => summary = true,
            "--board" if !board => board = true,
            "--diagnostics" if !diagnostics => diagnostics = true,
            "--events" if !events => events = true,
            "--after-seq" if after.is_none() => {
                after = Some(number(args.get(i + 1), 0, u64::MAX)?);
                i += 1;
            }
            "--since-seq" if since.is_none() => {
                since = Some(number(args.get(i + 1), 0, u64::MAX)?);
                i += 1;
            }
            "--cursor" if cursor.is_none() => {
                let raw = *args.get(i + 1)?;
                crate::watch::parse_cursor(raw)?;
                cursor = Some(raw.to_owned());
                i += 1;
            }
            "--max-events" if max.is_none() => {
                max = Some(number(args.get(i + 1), 1, crate::watch::MAX_EVENTS_CAP)?);
                i += 1;
            }
            "--timeout" if timeout.is_none() => {
                timeout = Some(number(args.get(i + 1), 1, crate::watch::TIMEOUT_CAP_S)?);
                i += 1;
            }
            _ => return None,
        }
        i += 1;
    }
    if diagnostics && (all || summary || board || watch) {
        return None;
    }
    if all && (s.run.is_some() || s.worktree.is_some() || summary) {
        return None;
    }
    if all && !board && (!watch || !events) {
        return None;
    }
    if (summary && watch) || (board && (summary || watch || s.worktree.is_some())) {
        return None;
    }
    if !watch && (events || max.is_some() || timeout.is_some()) {
        return None;
    }
    if !events && (after.is_some() || since.is_some() || cursor.is_some()) {
        return None;
    }
    if cursor.is_some() && (!all || after.is_some() || since.is_some()) {
        return None;
    }
    if after.is_some() && since.is_some() {
        return None;
    }
    Some(StatusOpts {
        select: s,
        summary,
        board,
        diagnostics,
        all,
        watch: watch.then(|| crate::watch::WatchOpts {
            events,
            after_seq: after.unwrap_or(0),
            since_seq: since.unwrap_or(0),
            max_events: max.unwrap_or(crate::watch::MAX_EVENTS_DEFAULT),
            timeout_s: timeout.unwrap_or(crate::watch::TIMEOUT_DEFAULT_S),
            cursor,
        }),
    })
}

/// What `af status` was asked for.
#[derive(Debug)]
pub struct StatusOpts {
    pub select: Select,
    pub watch: Option<crate::watch::WatchOpts>,
    /// `--summary`: the human done-evidence card of an ended run (§6).
    pub summary: bool,
    /// `--board`: machine-readable `af-board/1` snapshot (CONTRACTS.md §3.7).
    pub board: bool,
    pub diagnostics: bool,
    pub all: bool,
}

pub fn diagnostics_cmd(opts: &StatusOpts) -> Outcome {
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let selected = resolve(&w, &views, &opts.select, false)?;
    if let Some(run) = &selected {
        refuse_foreign(&w, &views, run)?;
        if opts.select.run.is_some() && !views.iter().any(|v| v.run == *run) {
            return Err((format!("no such run: {run}"), 2));
        }
    }
    Ok((
        crate::line(&crate::diag_read::show(&w.common, selected.as_deref())),
        0,
    ))
}

/// `af status --summary` (§6, freeze sheet P4): the done-evidence card of
/// the selected ended run; an active run is rc 2 (#232 — a running worker's
/// path never gets the reviewers' judgement through this card).
pub fn summary_cmd(opts: &StatusOpts) -> Outcome {
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = resolve(&w, &views, &opts.select, true)?
        .ok_or_else(|| ("status --summary names a run (--run <id>)".to_owned(), 2))?;
    refuse_foreign(&w, &views, &run)?;
    let view = views
        .iter()
        .find(|v| v.run == run)
        .ok_or_else(|| (format!("no such run: {run}"), 2))?;
    let records = view.records.as_deref().ok_or_else(|| {
        (
            format!("the ledger of run {run} cannot be read — `af status --run {run}` reports why"),
            2,
        )
    })?;
    let dir = crate::store::RunDir::open(&w.common, &run).ok();
    match crate::summary::card_with_dir(&run, records, dir.as_ref()) {
        Some(card) => Ok((crate::line(&card), 0)),
        None => Err((
            format!(
                "run {run} has not ended: the summary is for an ended run (done or aborted) — \
                 `af status --run {run}` shows a running one"
            ),
            2,
        )),
    }
}

// --- verify-done ---------------------------------------------------------------------------

/// `af verify-done [--run <id>] [--worktree int-<run>]` (§6): each option once.
pub fn parse_verify_done(args: &[&str]) -> Option<Select> {
    let mut s = Select::default();
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" if s.run.is_none() => {
                let id = args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                s.run = Some((*id).to_owned());
                i += 1;
            }
            "--worktree" if s.worktree.is_none() => {
                s.worktree = Some((*args.get(i + 1)?).to_owned());
                i += 1;
            }
            _ => return None,
        }
        i += 1;
    }
    Some(s)
}

/// `af verify-done` (§6, §16 CI): the selected run's Decision as a verdict
/// and an exit code — 0 only when the ledger records `run.done`, 2 for
/// `blocked` (with `done_unmet.missing[]` as `missing`) and for a run not
/// done. A pure function of the ledger: nothing is written or observed.
pub fn verify_done_cmd(sel: &Select) -> Outcome {
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = resolve(&w, &views, sel, true)?.expect("required");
    refuse_foreign(&w, &views, &run)?;
    let dir = open_run(&w.common, &run)?;
    let read = read_records(&dir)?;
    // Damage and newer schemas are reported as `blocked` before the kit
    // check (the order of `continue`).
    if read.error.is_none()
        && let Some(pinned) = pinned_kit(&read.ledger.records)
        && pinned != VERSION
    {
        return Err((
            format!(
                "run {run} was started by kit {pinned}; this kit is {VERSION} (kit mismatch) — verify it \
                 with the kit that started it (status, abort and replay run on any kit)"
            ),
            2,
        ));
    }
    if read.error.is_none()
        && let Err(reason) = crate::judge_rules::judge_rules_compat(&read.ledger.records)
    {
        return Err((
            format!(
                "run {run}: incompatible judge_rules ({reason}) (verify-done judge_rules mismatch) — \
                 status, abort and replay run on any kit"
            ),
            2,
        ));
    }
    let decision = af_core::decide_read(&read);
    let recorded_done = || {
        read.ledger
            .records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)))
    };
    let (verdict, missing) = match &decision {
        Decision::Blocked(Blocked::DoneUnmet { missing }) => ("blocked", missing.clone()),
        Decision::Blocked(_) => ("blocked", Vec::new()),
        Decision::Done if recorded_done() => ("done", Vec::new()),
        _ => ("not_done", Vec::new()),
    };
    let body = json!({"run": run, "verdict": verdict, "decision": decision, "missing": missing});
    if read.error.is_none()
        && let Some(paths) = target_changed_paths(&read.ledger.records)
    {
        eprintln!(
            "{}",
            target_changed_notice(&paths, &format!("--run {run}"), &run)
        );
    }
    Ok((line(&body), if verdict == "done" { 0 } else { 2 }))
}

fn layout(path: &Path, leader: &Path, state: Option<&Path>) -> &'static str {
    if path == leader {
        return "leader";
    }
    if state.is_some_and(|s| path.starts_with(s.join("worktrees"))) {
        return "central";
    }
    if path.starts_with(leader.join(".agent-flow").join("worktrees")) {
        return "legacy-leader";
    }
    let v1 = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .map(|p| p.join("worktrees"));
    if v1.is_some_and(|v| path.starts_with(v)) {
        return "legacy-state";
    }
    "external"
}

/// Whether the run's current attempt has a live owner binding (§33.8 (2),
/// G46): a projection of the binding log under the hook's own liveness
/// rule. Display only — never a `next()` input (INV-1).
fn binding_state(common: &Path, leader: &Path, run: &str, records: &[Record]) -> &'static str {
    if owner_session(common, leader, run, records).is_some() {
        "bound"
    } else {
        "unbound"
    }
}

/// The session id of the live owner binding of the run's current attempt.
fn owner_session(common: &Path, leader: &Path, run: &str, records: &[Record]) -> Option<String> {
    owner_binding(common, leader, run, records).map(|b| b.session_id)
}

fn owner_binding(
    common: &Path,
    leader: &Path,
    run: &str,
    records: &[Record],
) -> Option<af_boundary::binding::Binding> {
    let all = af_boundary::binding::read_run(common, run);
    let claim = claim::exists(leader, run);
    let attempt = af_boundary::binding::session_latest(records).attempt;
    all.iter()
        .find(|b| {
            b.run == run
                && b.attempt == attempt
                && af_boundary::binding::not_live(b, Some(records), claim, common, &all).is_none()
        })
        .cloned()
}

const PUBLIC_SESSION_ID_MAX: usize = 128;

pub(crate) fn public_owner_session_id(
    common: &Path,
    leader: &Path,
    run: &str,
    records: &[Record],
) -> Option<String> {
    let owner = owner_binding(common, leader, run, records)?;
    let id = owner.session_id.as_str();
    let opaque = (1..=PUBLIC_SESSION_ID_MAX).contains(&id.len())
        && !matches!(id, "." | "..")
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && af_core::secret::secret_shaped(id).is_none();
    (opaque && !session_was_resumed(Path::new(&owner.checkout), records, id)).then(|| id.to_owned())
}

fn session_was_resumed(ws: &Path, records: &[Record], session: &str) -> bool {
    use af_core::record::GenerationCause;
    if records.iter().any(|r| {
        matches!(&r.payload, Payload::SessionGeneration(g)
            if g.session_id == session && g.cause == GenerationCause::Resume)
    }) {
        return true;
    }
    match read_render_spool(ws) {
        Ok(None) => false,
        Ok(Some(bytes)) => resume_lines(&bytes, session).next().is_some(),
        Err(_) => true,
    }
}

pub(crate) fn owner_resume_uncollected(
    common: &Path,
    leader: &Path,
    run: &str,
    records: &[Record],
) -> bool {
    let Some(owner) = owner_binding(common, leader, run, records) else {
        return false;
    };
    if af_core::secret::secret_shaped(&owner.session_id).is_some() {
        return false;
    }
    let collected = records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::SessionGeneration(g) => Some(g.line + 1),
            _ => None,
        })
        .max()
        .unwrap_or(0);
    let Ok(Some(bytes)) = read_render_spool(Path::new(&owner.checkout)) else {
        return false;
    };
    resume_lines(&bytes, &owner.session_id).any(|(index, line)| {
        index >= collected && line["schema"] == 1 && line["channel"] == "session_render"
    })
}

fn read_render_spool(ws: &Path) -> io::Result<Option<Vec<u8>>> {
    let rel = Path::new(af_boundary::spool::SCRATCH).join(af_boundary::spool::RENDERS);
    if af_install::fsutil::unsafe_component(ws, &rel).is_some() {
        return Err(io::Error::other("render spool path is not plain"));
    }
    let path = ws.join(rel);
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.len() > crate::hook::MAX_RENDER_SPOOL_BYTES => {
            Err(io::Error::other("render spool is too large"))
        }
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => af_install::fsutil::read_regular(&path),
    }
}

fn resume_lines<'a>(bytes: &'a [u8], session: &'a str) -> impl Iterator<Item = (u64, Value)> + 'a {
    (0u64..)
        .zip(bytes.split(|b| *b == b'\n'))
        .filter_map(|(index, line)| Some((index, serde_json::from_slice::<Value>(line).ok()?)))
        .filter(move |(_, line)| {
            line["event"] == "session_start"
                && line["cause"] == "resume"
                && line["session_id"] == session
        })
}

/// Whether the leader's recorded Claude registration file holds, **now**,
/// the managed hook `name` on `event` (§33.11 C-2: a removed block or a
/// `--bare` session is not "registered", whatever kit.json recorded; §32.x
/// `feat/1b-multi` 1: the shared form reads `.claude/settings.json`).
pub(crate) fn hook_registered_now(leader: &Path, event: &str, name: &str) -> bool {
    let Some(af_install::kitjson::Installed::Present(record)) = af_install::self_installation()
    else {
        return false;
    };
    let needle = format!(" hook {name}");
    af_install::status::claude_projection_now(leader, &record)
        .unwrap_or_default()
        .iter()
        .any(|e| {
            e["event"] == event
                && e["hook"]["command"]
                    .as_str()
                    .is_some_and(|c| c.contains(&needle))
        })
}

/// §8.2 hook silent (2026-10-28 definition): the current attempt has a live
/// owner, the controller recorded a worker change (`evidence.tree`) since
/// the attempt was reserved, and the ws command spool holds no record of
/// that attempt. Display only.
pub(crate) fn hook_silent(
    common: &Path,
    leader: &Path,
    run: &str,
    records: &[Record],
    ws: Option<&Path>,
) -> bool {
    let (Some(ws), Some(_)) = (ws, owner_session(common, leader, run, records)) else {
        return false;
    };
    let session = af_core::next::session_task(records);
    let Some(reserved) = records.iter().rposition(
        |r| matches!(&r.payload, Payload::AttemptReserved(a) if Some(a.task.as_str()) == session),
    ) else {
        return false;
    };
    // A worker change: a tree sha in the attempt's window that differs from
    // the tree the attempt started from (the latest one before it, else the
    // first one inside it) — the first observation itself is not a change.
    let sha_of = |r: &Record| match &r.payload {
        Payload::EvidenceTree(t) => Some(t.sha.clone()),
        _ => None,
    };
    let window: Vec<String> = records[reserved..].iter().filter_map(sha_of).collect();
    let Some(start) = records[..reserved]
        .iter()
        .rev()
        .find_map(sha_of)
        .or_else(|| window.first().cloned())
    else {
        return false;
    };
    if !window.iter().any(|sha| *sha != start) {
        return false;
    }
    let attempt = af_boundary::binding::session_latest(records).attempt;
    let spooled = af_install::fsutil::read_regular(
        &ws.join(af_boundary::spool::SCRATCH)
            .join(af_boundary::spool::FILE),
    )
    .ok()
    .flatten()
    .is_some_and(|bytes| {
        bytes
            .split(|b| *b == b'\n')
            .filter_map(|l| serde_json::from_slice::<Value>(l).ok())
            .any(|v| v["attempt_hint"].as_u64() == Some(attempt))
    });
    !spooled
}

/// `render.retention` (§33.10·§33.11): `observed` only when `session-render`
/// is registered in the settings file now, the hooks are not silent, the
/// owner session's latest PreCompact is followed by a generation, and the
/// current attempt has a submission in the owner session's current
/// generation; `unknown` otherwise. A snapshot of what was observed — an
/// unobserved later compaction is not excluded.
fn retention(
    common: &Path,
    leader: &Path,
    run: &str,
    records: &[Record],
    silent: bool,
) -> &'static str {
    if silent || !hook_registered_now(leader, "SessionStart", "session-render") {
        return "unknown";
    }
    let Some(owner) = owner_session(common, leader, run, records) else {
        return "unknown";
    };
    let last_generation = records.iter().rposition(
        |r| matches!(&r.payload, Payload::SessionGeneration(g) if g.session_id == owner),
    );
    let last_compacting = records.iter().rposition(
        |r| matches!(&r.payload, Payload::SessionCompacting(c) if c.session_id == owner),
    );
    if last_compacting.is_some() && last_compacting > last_generation {
        return "unknown"; // a compaction began and no re-injection was seen
    }
    let generation = records
        .iter()
        .filter(|r| matches!(&r.payload, Payload::SessionGeneration(g) if g.session_id == owner))
        .count() as u64;
    let attempt = af_boundary::binding::session_latest(records).attempt;
    let observed = records.iter().any(|r| {
        matches!(&r.payload, Payload::RenderSubmitted(s)
            if s.attempt == Some(attempt) && s.generation == Some(generation)
                && s.scope == SubmitScope::Full)
    });
    if observed { "observed" } else { "unknown" }
}

/// The `status` host card (§32.x feat/1b-host-conformance, #295): one line from
/// the recorded `run.created.host_compat` and `hook_silent` only — display,
/// never a judgement; a run without a recorded grade shows `grade: unknown`.
fn host_card(records: &[Record], silent: bool) -> Option<String> {
    let compat = records.iter().find_map(|r| match &r.payload {
        Payload::RunCreated(c) => Some(&c.host_compat),
        _ => None,
    })?;
    let one_line = |s: &str| {
        s.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .collect::<String>()
    };
    let roles = if compat.roles.is_empty() {
        "none".to_owned()
    } else {
        one_line(&compat.roles.join(", "))
    };
    Some(format!(
        "host: {} · {} · roles: {roles} · grade: {} · last verified: {} · hook silent: {}",
        one_line(&compat.host),
        if compat.registered {
            "registered"
        } else {
            "not registered"
        },
        compat
            .grade
            .as_deref()
            .map_or_else(|| "unknown".to_owned(), one_line),
        compat
            .last_verified_version
            .as_deref()
            .map_or_else(|| "none".to_owned(), one_line),
        if silent { "yes" } else { "no" },
    ))
}

fn row_projection(row: &mut Value, view: &RunView, w: &Where, now: i64) {
    let Some(records) = view.records.as_deref() else {
        if view.claim && !view.active {
            row["hint"] = json!(format!(
                "the run is not active (ledger unreadable or ended) and its claim remains (stale) — `af abort --run {0}` or `af reconcile --run {0}` removes it",
                view.run
            ));
        }
        return;
    };
    row["label"] = json!(project::label(records));
    let decision = af_core::decide_read(&af_core::Read {
        ledger: af_core::Ledger {
            records: records.to_vec(),
        },
        error: None,
    });
    row["phase"] = json!(project::phase(records, &decision));
    // A run that ended as a report (proposal figure-out-graph §3.3).
    if let Some(disposition) = records.iter().find_map(|r| match &r.payload {
        Payload::RunDone(d) => d.disposition,
        _ => None,
    }) {
        row["disposition"] = json!(disposition);
    }
    if let Some(bundle) = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b),
        _ => None,
    }) {
        row["composition"] = json!(format!("{}@{}", bundle.graph.id, bundle.graph.version));
        // Proposal work-type-router §3.4: an agent's choice (`start --route`)
        // is shown — display and measurement only; explicit and team-pinned
        // runs keep their rows as they were.
        if bundle.graph.selected_by == af_core::record::GraphSelectedBy::Agent {
            row["composition_selected_by"] = json!("agent");
        }
        row["stacks"] = json!(
            bundle
                .profile
                .stacks
                .iter()
                .map(|s| json!({"id": s.id, "profile": s.profile, "root": s.root, "selected_by": s.selected_by}))
                .collect::<Vec<_>>()
        );
        let digests: Map<String, Value> = af_core::sort::json_map(
            bundle
                .profile
                .stacks
                .iter()
                .map(|s| (s.id.clone(), json!(s.digest))),
        );
        row["profile_digests"] = Value::Object(digests);
        // The card line (R15 §2.6, PR 17): pin and ledger facts only.
        row["stacks_card"] = json!(crate::stack_staging::card(records));
        // The skills line (R14 r1 §3.5, PR 16): pin and ledger facts + pending staging.
        row["skills_card"] = json!(crate::skill_cmd::card(
            records,
            crate::skill_cmd::pending(&w.common)
        ));
    }
    if let Some((name, path)) = &view.ws {
        let present = af_boundary::repo::registration(&w.common, path).is_some();
        row["ws"] = json!({"name": name, "path": path.to_string_lossy(), "present": present, "live": view.ws_live});
        row["next_command"] = json!(
            project::next_command(&view.run, name, &decision)
                .map(|_| format!("af status --worktree {name}"))
        );
        let (_, lock) = index_lock(&w.common, name, path);
        row["stale_index_lock"] = match std::fs::symlink_metadata(&lock) {
            Ok(meta) => {
                use std::os::unix::fs::MetadataExt;
                json!({
                    "path": lock.to_string_lossy(),
                    "age_s": now.saturating_sub(meta.mtime()).max(0),
                    // §6 v2.10.11: run from the int ws itself (the call-site rule).
                    "command": "af continue --clear-stale-lock",
                    "cwd": path.to_string_lossy(),
                })
            }
            Err(_) => Value::Null,
        };
    }
    let last = project::last_progress_at(records);
    let idle = last
        .as_deref()
        .and_then(project::epoch_seconds)
        .map(|t| (now - t).max(0));
    row["last_progress_at"] = json!(last);
    row["idle_for_s"] = json!(idle);
    row["waiting_on"] = json!(project::waiting_on(&decision));
    row["stale"] = json!(match (project::stale_run_days(records), idle) {
        (Some(days), Some(idle)) => !runsel::ended(records) && idle > i64::from(days) * 86_400,
        _ => false,
    });
    if let Some(paths) = target_changed_paths(records) {
        let selector = view.ws.as_ref().map_or_else(
            || format!("--run {}", view.run),
            |(name, _)| format!("--worktree {name}"),
        );
        row["verification_target_changed"] =
            json!({"paths": paths, "exit": target_changed_exit(&selector, &view.run)});
    }
    row["block_count"] = json!(project::block_count(records));
    row["binding"] = json!(binding_state(&w.common, &w.leader, &view.run, records));
    let ws_path = view.ws.as_ref().map(|(_, path)| path.as_path());
    let silent = hook_silent(&w.common, &w.leader, &view.run, records, ws_path);
    row["hook_silent"] = json!(silent);
    row["host_card"] = json!(host_card(records, silent));
    // G-P21 (§32.x feat/1b-observability 4): the pinned subagent policy and
    // its stage-1 grade (a host session cannot enforce it) — display only.
    row["subagents"] = records
        .iter()
        .find_map(|r| match &r.payload {
            Payload::PolicyPinned(l) => l.subagents,
            _ => None,
        })
        .map_or(Value::Null, |p| {
            json!({"policy": p.name(),
                   "enforcement": (p != af_core::policy::Subagents::On).then_some("advisory")})
        });
    // §33.1: `delivery` is the channel plan at emit time; `submitted` the
    // latest observed submission; `retention` is never claimed in 1a.
    let delivery = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) => Some(json!(e.delivery)),
        _ => None,
    });
    let submitted = records.iter().rev().find_map(|r| match &r.payload {
        // §33.13: a bounded submission names its scope.
        Payload::RenderSubmitted(s) => Some(match (s.scope, json!(s.channel), json!(s.scope)) {
            (SubmitScope::Full, channel, _) => channel,
            (_, Value::String(channel), Value::String(scope)) => {
                json!(format!("{channel}({scope})"))
            }
            (_, channel, _) => channel,
        }),
        _ => None,
    });
    // #102 P3c: a `full` submission carries the whole render, which is not
    // the skills' bodies when the render names their pinned files instead
    // (index form) — say which, so `full` is not read as "bodies delivered".
    let skill_bodies = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) => {
            let index = e
                .skills
                .iter()
                .filter(|s| s.form.as_deref() == Some("index"))
                .count();
            Some(match (e.skills.len(), index) {
                (0, _) => "none",
                (_, 0) => "inline",
                (n, i) if n == i => "pointers",
                _ => "mixed",
            })
        }
        _ => None,
    });
    row["render"] = match delivery {
        None => Value::Null,
        Some(delivery) => json!({
            "delivery": delivery,
            "submitted": submitted.unwrap_or_else(|| json!("none")),
            "skill_bodies": skill_bodies,
            "retention": retention(&w.common, &w.leader, &view.run, records, silent),
        }),
    };
    row["skills_read"] = skills_read(records);
    row["elapsed"] = project::elapsed(records);
    row["kit_version"] = json!({"running": VERSION, "pinned": pinned_kit(records)});
    if view.claim && !view.active {
        let has_done = records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)));
        row["hint"] = json!(if has_done {
            format!(
                "the run ended but its claim remains (stale) — `af continue --run {0}` or `af abort --run {0}` removes it",
                view.run
            )
        } else {
            format!(
                "the run ended (aborted) but its claim remains (stale) — `af abort --run {0}` or `af reconcile --run {0}` removes it",
                view.run
            )
        });
    }
}

pub fn status_cmd(opts: &StatusOpts) -> Outcome {
    if let Some(watch) = &opts.watch {
        if opts.all {
            return crate::watch::run_all(watch);
        }
        return crate::watch::run(&opts.select, watch);
    }
    let sel = &opts.select;
    let cwd = std::env::current_dir().map_err(|e| (format!("working directory: {e}"), 2))?;
    let env = af_install::state_root::Env::from_process();
    let mut report = af_install::status::report(&cwd, &env).map_err(|e| (e, 2))?;
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let selected = resolve(&w, &views, sel, false)?;
    if let Some(run) = &selected {
        refuse_foreign(&w, &views, run)?;
        if sel.run.is_some() && !views.iter().any(|v| v.run == *run) {
            return Err((format!("no such run: {run}"), 2));
        }
    }
    let now = i64::try_from(now_secs()).unwrap_or(0);
    let state = af_install::state_root::state_root(&env).ok();
    if let Some(rows) = report["runs"].as_array_mut() {
        for row in rows {
            let Some(id) = row["run"].as_str().map(str::to_owned) else {
                continue;
            };
            if let Some(view) = views.iter().find(|v| v.run == id) {
                row_projection(row, view, &w, now);
                let live = view.records.as_deref().is_some_and(|r| !runsel::ended(r));
                if live || selected.as_deref() == Some(id.as_str()) {
                    row["hook_diagnostics"] = crate::diag_read::run_summary(&w.common, &id);
                }
            }
        }
    }
    let checkouts: Vec<Value> = af_boundary::repo::checkouts(&w.leader, &w.common)
        .into_iter()
        .map(|path| {
            let owner = views.iter().find(|v| {
                v.ws.as_ref().is_some_and(|(_, p)| {
                    std::fs::canonicalize(p).unwrap_or_else(|_| p.clone()) == path
                })
            });
            json!({
                "path": path.to_string_lossy(),
                "layout": layout(&path, &w.leader, state.as_deref()),
                "run": owner.map(|v| v.run.clone()),
            })
        })
        .collect();
    report["checkouts"] = json!(checkouts);
    // Starts killed mid-write (§14.1 v2.10.10): the next `start` undoes them.
    report["interrupted_starts"] = crate::journal::interrupted(&w.leader, &w.common);
    let user_skills_removing: Vec<Value> = state
        .as_deref()
        .map(af_install::user_skills::View::load)
        .map(|v| {
            v.removing()
                .into_iter()
                .map(|name| json!({"name": name, "state": crate::skillset::REMOVING}))
                .collect()
        })
        .unwrap_or_default();
    report["user_skills_removing"] = json!(user_skills_removing);
    report["selected"] = json!(selected);
    let mut tail = String::new();
    if let Some(run) = &selected
        && let Some(view) = views.iter().find(|v| v.run == *run)
        && let (Some(records), Some((name, _))) = (view.records.as_deref(), view.ws.as_ref())
    {
        let decision = af_core::decide_read(&af_core::Read {
            ledger: af_core::Ledger {
                records: records.to_vec(),
            },
            error: None,
        });
        // observed_now: a read-only observation (no record, §6 status).
        let mut now_obs = Map::new();
        if let Ok(dir) = RunDir::open(&w.common, run) {
            now_obs.insert("bundle".into(), bundle_label(&dir, records));
            let latest = observe::observations(records).last().copied().cloned();
            let leader = match (latest.as_ref(), ctl(&w.common), runsel::ended(records)) {
                (None, _, _) | (_, _, true) => "none",
                (Some(_), None, _) => "unmeasured",
                (Some(l), Some(ctl), _) => match observe::measure(&w.leader, &w.common, &ctl) {
                    Ok(m) => observe::now_vs_recorded(Some(l), &m),
                    Err(_) => "unmeasured",
                },
            };
            now_obs.insert("leader".into(), json!(leader));
            if leader == "changed" {
                now_obs.insert(
                    "hint".into(),
                    json!(format!(
                        "기록 후 변화 — `af continue --worktree {name}`로 재보고"
                    )),
                );
            }
            let principal = principal::of_run_scoped(Some(&w.common), Some(run), records);
            let token = (principal == Principal::Human)
                .then(|| token_of(&dir, run, records))
                .flatten();
            let mut status = project::status_json(run, name, records, &decision, token.as_deref());
            mark_verify_running(&w.common, &mut status, records, run, &decision);
            tail = project::v1_lines(&status);
        }
        if let Some(rows) = report["runs"].as_array_mut()
            && let Some(row) = rows.iter_mut().find(|r| r["run"] == json!(run))
        {
            row["observed_now"] = Value::Object(now_obs);
            row["next_command"] = json!(project::next_command(run, name, &decision));
        }
    }
    let mut out = line(&report);
    out.push_str(&tail);
    Ok((out, 0))
}

// --- abort ---------------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct AbortOpts {
    pub select: Select,
    pub request: Option<String>,
    pub origin: Option<String>,
    pub cause: Option<String>,
    pub budget: Option<u64>,
    pub request_guard: bool,
}

pub fn parse_abort(args: &[&str]) -> Option<AbortOpts> {
    if args == ["--request-guard"] {
        return Some(AbortOpts {
            request_guard: true,
            ..AbortOpts::default()
        });
    }
    let mut opts = AbortOpts::default();
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" if opts.select.run.is_none() => {
                let id = *args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                opts.select.run = Some(id.to_owned());
                i += 2;
            }
            "--request" if opts.request.is_none() => {
                let id = *args.get(i + 1)?;
                opts.request = Some(crate::control::canonicalize_uuid(id)?);
                i += 2;
            }
            "--origin" if opts.origin.is_none() => {
                let origin = *args.get(i + 1)?;
                if !crate::control::valid_origin(origin) {
                    return None;
                }
                opts.origin = Some(origin.to_owned());
                i += 2;
            }
            "--cause" if opts.cause.is_none() => {
                let cause = *args.get(i + 1)?;
                if !matches!(cause, "user" | "hold") {
                    return None;
                }
                opts.cause = Some(cause.to_owned());
                i += 2;
            }
            "--budget" if opts.budget.is_none() => {
                let raw = *args.get(i + 1)?;
                let secs = raw.parse::<u64>().ok().filter(|&n| n >= 1)?;
                opts.budget = Some(secs);
                i += 2;
            }
            _ => return None,
        }
    }
    let selectors = usize::from(opts.select.run.is_some())
        + usize::from(opts.request.is_some())
        + usize::from(opts.origin.is_some());
    if selectors > 1 {
        return None;
    }
    Some(opts)
}

fn aborted_record(
    run: &str,
    principal: Principal,
    cause: Option<&str>,
    has_afdesk_ctx: bool,
    baseline_compat: bool,
) -> Map<String, Value> {
    let actor = json!({"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}});
    let mut payload = json!({
        "authorized_by": principal.authorized_by(),
        "recorded_by": {"kind": "controller"},
    });
    if !baseline_compat && (cause.is_some() || has_afdesk_ctx) {
        payload["via"] = json!("command");
        if cause == Some("hold") {
            payload["cause"] = json!("hold");
        }
    }
    let mut record = start::record("run.aborted", payload, actor, None, None);
    record.insert("run".into(), json!(run));
    record
}

fn real_dir(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "{} is not a directory",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            std::fs::create_dir(path)?;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
        }
        Err(e) => Err(e),
    }
}

fn seal_archive(
    common: &Path,
    run: &str,
    bytes: &[u8],
    kind: &str,
    last_valid: &str,
    valid: usize,
) -> io::Result<PathBuf> {
    // §5 v2.10.11 boundary: an undeterminable state root or an unusable
    // (malformed, unrestorable) repo-id seals into the run directory's own
    // `archive/`; a failure to write below a determined state root is an error.
    let state = af_install::state_root::state_root(&af_install::state_root::Env::from_process());
    let repo = match start::repo_id(common) {
        Ok(id) => Some(id),
        Err(e) if e.kind() == io::ErrorKind::InvalidData => None,
        Err(e) => return Err(e),
    };
    let (parent, name) = match (state, repo) {
        (Ok(state), Some(repo)) => {
            let parent = state.join("archive").join(&repo);
            // The state root's ancestors are the user's (`~/.local/state`), made like XDG does.
            if let Some(up) = state.parent() {
                std::fs::create_dir_all(up)?;
            }
            for d in [state.clone(), state.join("archive"), parent.clone()] {
                real_dir(&d)?;
            }
            (parent, run.to_owned())
        }
        _ => (
            common.join("agent-flow").join("runs").join(run),
            "archive".to_owned(),
        ),
    };
    let dir = parent.join(&name);
    let mut seal = json!({
        "run": run,
        "kind": kind,
        "last_valid_hash": last_valid,
        "valid_records": valid,
        "ts": crate::now_rfc3339(),
    });
    match std::fs::symlink_metadata(&dir) {
        Ok(_) if scope::sealed_archive_matches(&dir, bytes, &seal) => return Ok(dir),
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{} does not match the ledger and its seal", dir.display()),
            ));
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    seal["files"] = json!([{
        "path": "ledger.jsonl",
        "sha256": af_core::ledger::sha256_hex(bytes),
        "bytes": bytes.len(),
    }]);
    let tmp = parent.join(format!(".{name}.tmp-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let result = (|| -> io::Result<()> {
        use std::io::Write;
        real_dir(&tmp)?;
        for (name, content) in [
            ("ledger.jsonl", bytes.to_vec()),
            ("seal.json", line(&seal).into_bytes()),
        ] {
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(tmp.join(name))?;
            file.write_all(&content)?;
            file.sync_all()?;
        }
        std::fs::rename(&tmp, &dir)?;
        if let Ok(d) = std::fs::File::open(&parent) {
            let _ = d.sync_all();
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(&tmp);
    }
    result.map(|()| dir)
}

/// Close the start journal of `run` under the workspace-creation lock
/// (§6·§14.1 v2.10.11): undo what is safe, report what is left. `None` when,
/// re-checked under the lock, the start is no longer pre-genesis (it
/// finished or committed meanwhile).
fn close_start_journal(
    w: &Where,
    run: &str,
    budget_dl: std::time::Instant,
) -> Result<Option<Value>, (String, u8)> {
    let ctl = ctl(&w.common).ok_or_else(|| {
        (
            "git is not pinned in kit.json (toolchain.git) — rerun `af install`".to_owned(),
            2,
        )
    })?;
    let rem = budget_dl.saturating_duration_since(std::time::Instant::now());
    if rem.is_zero() {
        return Err((
            "busy: abort budget exceeded waiting for worktree-create.lock".to_owned(),
            3,
        ));
    }
    let lock_dl = std::time::Instant::now()
        + rem.min(crate::seams::lock_deadline(std::time::Duration::from_secs(
            60,
        )));
    let lock = crate::control::TimedLock::acquire_until(
        &crate::journal::lock_path(&w.common),
        "close-start-journal",
        lock_dl,
        crate::control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        crate::control::LockError::Busy(m) => (format!("busy: {m}"), 3),
        crate::control::LockError::Io(ioe) => (format!("worktree-create.lock: {ioe}"), 1),
    })?;
    let ledger = w
        .common
        .join("agent-flow")
        .join("runs")
        .join(run)
        .join("ledger.jsonl");
    if !crate::journal::exists(&w.common, run) || std::fs::symlink_metadata(&ledger).is_ok() {
        return Ok(None);
    }
    let body = crate::journal::close_until(&ctl, &w.leader, &w.common, run, budget_dl)?;
    drop(lock);
    Ok(Some(body))
}

pub(crate) fn recovery_list(common: &Path, run: &str, dl: std::time::Instant) -> Vec<&'static str> {
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let mut r = Vec::new();
    if crate::control::run_guard_is_valid(&run_dir) {
        r.push("guard");
    }
    if crate::scope::has_live_supervisor(common, run) {
        r.push("supervisor");
    }
    let timer_deadline = dl.min(std::time::Instant::now() + std::time::Duration::from_millis(250));
    if crate::control::timer_unit_is_active_until(&run_dir, timer_deadline) {
        r.push("timer");
    }
    r.push("next_af_call");
    r
}

fn is_best_effort_scope(lookup: &crate::scope::RunScopeLookup) -> bool {
    matches!(lookup, crate::scope::RunScopeLookup::ActiveGradeC { .. })
}

fn attach_guarantee(body: &mut Value, common: &Path, run: &str) {
    if crate::scope::run_is_best_effort(common, Some(run))
        || is_best_effort_scope(&crate::scope::lookup_run_scope(common, run))
    {
        body["guarantee"] = json!("best_effort");
    }
}

fn accepted_pending_outcome(
    common: &Path,
    run: &str,
    action: Option<&str>,
    appended: Option<&[u64]>,
    claim_released: Option<bool>,
    pending: Vec<Value>,
    budget_dl: std::time::Instant,
) -> Outcome {
    let mut body = json!({
        "accepted": true,
        "run": run,
        "pending": pending,
        "recovery": recovery_list(common, run, budget_dl),
    });
    if let Some(a) = action {
        body["action"] = json!(a);
    }
    if let Some(app) = appended {
        body["appended"] = json!(app);
    }
    if let Some(rel) = claim_released {
        body["claim_released"] = json!(rel);
    }
    attach_guarantee(&mut body, common, run);
    Ok((line(&body), 4))
}

/// `abort` of a run whose lock names two inodes (design G44, §32.x PR 15:
/// abort-only `runtime_replaced`). The lock cannot be trusted, so it is not
/// taken: once every spawned worker the ledger records has ended, the run
/// directory is moved whole to `<common>/agent-flow/archive/replaced/<run>-<n>/`
/// (same filesystem, outside `runs/`) and the claim is released. A ledger name
/// that is not a regular file has no records to name a worker: the directory is
/// moved without that check (`workers: "unknown"`, §14.1) — but a reviewer a
/// receipt names is ended first, and one whose end is not confirmed stops the
/// abort (rc 2, nothing moved, the claim kept: the same `abort` retries).
fn abort_replaced(
    w: &Where,
    run: &str,
    dir: &RunDir,
    path: &Path,
    mut pending: Vec<String>,
    intent_published: bool,
    budget_dl: std::time::Instant,
) -> Outcome {
    let convert_err = |mut p: Vec<String>, item: &str, msg: String, code: u8| -> Outcome {
        if !intent_published {
            return Err((msg, code));
        }
        if !p.iter().any(|x| x == item) {
            p.push(item.to_owned());
        }
        let vals: Vec<Value> = p.into_iter().map(Value::String).collect();
        accepted_pending_outcome(&w.common, run, None, None, None, vals, budget_dl)
    };
    let unreadable = match dir.ledger_not_regular() {
        Ok(u) => u,
        Err(e) => {
            return convert_err(
                pending,
                "ledger_unreadable",
                format!("cannot read ledger: {e}"),
                1,
            );
        }
    };
    let mut records = Vec::new();
    if unreadable.is_none() {
        let bytes = match dir.read_ledger() {
            Ok(b) => b,
            Err(e) => {
                return convert_err(
                    pending,
                    "ledger_unreadable",
                    format!("cannot read ledger: {e}"),
                    1,
                );
            }
        };
        records = af_core::read(&bytes, run).ledger.records;
        for record in &records {
            if let Payload::WorkerStarted(started) = &record.payload
                && started.kind == af_core::record::WorkerKind::Spawned
                && let (Some(pid), Some(start)) = (started.pid, started.start_time)
                && af_sandbox::still_running(pid, start)
            {
                return convert_err(
                    pending,
                    "lock_holder",
                    format!(
                        "run {run}: its run lock was replaced (runtime_replaced) and worker pid {pid} the ledger \
                         records is still running — end that process (an environment action), then run \
                         `af abort --run {run}` again; nothing was moved"
                    ),
                    2,
                );
            }
        }
    }
    // Confirm any active execution scope is killed and empty BEFORE moving the run dir
    // or touching reviewers (#129 M4 / #165 M8).
    let scope_lookup = crate::scope::lookup_run_scope(&w.common, run);
    let (empty_ok, mut leaf_items) = crate::scope::confirm_empty_under_lock(
        &scope_lookup,
        &w.common,
        run,
        budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5)),
    );
    if !empty_ok {
        pending.append(&mut leaf_items);
        let item = if pending.is_empty() {
            "rmdir"
        } else {
            "lock_holder"
        };
        if intent_published {
            let vals: Vec<Value> = if pending.is_empty() {
                vec![json!("rmdir")]
            } else {
                pending.into_iter().map(Value::String).collect()
            };
            return accepted_pending_outcome(&w.common, run, None, None, None, vals, budget_dl);
        }
        return convert_err(
            pending,
            item,
            format!(
                "run {run}: its run lock was replaced (runtime_replaced) and execution scope \
                 could not be confirmed empty — nothing was moved; run `af abort --run {run}` again"
            ),
            2,
        );
    }
    // Without records no worker is named, but on legacy unscoped runs a reviewer is:
    // end it BEFORE anything moves (Grade A scoped runs were already killed via cgroup above).
    let reviewers = if unreadable.is_some()
        && matches!(scope_lookup, crate::scope::RunScopeLookup::Unscoped)
    {
        let reviewers = crate::review::end_reviewers_by_id_until(Some(&w.common), run, budget_dl);
        if !reviewers.unconfirmed.is_empty() {
            return convert_err(
                pending,
                "verify_dir",
                format!(
                    "run {run}: its run lock was replaced (runtime_replaced) and a reviewer process \
                     could not be confirmed ended — end that process (an environment action), then run \
                     `af abort --run {run}` again; nothing was moved"
                ),
                2,
            );
        }
        Some(reviewers)
    } else {
        None
    };
    if let crate::scope::RunScopeLookup::Active { scope: sc, .. } = &scope_lookup {
        let _ = sc.remove();
    }
    // If prior intent publish left `intent_durability`, attempt dir fsync before archiving (`#83` M1).
    if pending.iter().any(|p| p == "intent_durability")
        && !crate::seams::disabled("intent_fsync")
        && dir.fsync_dir().is_ok()
    {
        pending.retain(|p| p != "intent_durability");
    }
    // Capture pinned `state_root` strictly BEFORE moving `path` into `archive/replaced/` (#152 M4).
    let pinned_state = crate::scope::read_pinned_state_root_strict(&w.common, run);
    let archive = w.common.join("agent-flow").join("archive").join("replaced");
    if let Err(e) = std::fs::create_dir_all(&archive) {
        return convert_err(
            pending,
            "stale_files",
            format!("cannot create {}: {e}", archive.display()),
            1,
        );
    }
    let mut n = 1;
    let target = loop {
        let candidate = archive.join(format!("{run}-{n}"));
        if std::fs::symlink_metadata(&candidate).is_err() {
            break candidate;
        }
        n += 1;
    };
    let action = match std::fs::rename(path, &target) {
        Ok(()) => "replaced_archived",
        Err(e) if e.kind() == io::ErrorKind::NotFound => "already_archived",
        Err(e) => {
            return convert_err(
                pending,
                "stale_files",
                format!("cannot move the run directory of {run}: {e}"),
                1,
            );
        }
    };
    let released = match claim::release(&w.leader, run) {
        Ok(r) => r,
        Err(e) => {
            return convert_err(
                pending,
                "claim",
                format!("cannot release the claim: {e}"),
                1,
            );
        }
    };
    let mut body =
        json!({"run": run, "action": action, "appended": [], "claim_released": released});
    if let Some(reviewers) = &reviewers {
        // No records name the repository or the workers (§14.1); the reviewers
        // are already ended.
        finish_unreadable_run_cleanup_with_pin(&pinned_state, run, &mut body, reviewers);
    } else if unreadable.is_some() {
        verify::remove_ended_run_dirs_by_id_with_pin(&pinned_state, run, &[]);
        body["workers"] = json!("unknown");
        eprintln!(
            "af: run {run}: the ledger could not be read, so the end of its worker processes was not \
             confirmed; ending any process that remains is an environment action"
        );
    } else if let Err(e) = verify::remove_run_dirs_with_pin(&pinned_state, &records, run) {
        return convert_err(
            pending,
            "verify_dir",
            format!("cannot remove verify directories of {run}: {e}"),
            1,
        );
    }
    if !matches!(pinned_state, crate::scope::PinnedStateRoot::Invalid) {
        let _ = crate::scope::remove_run_caches_only(&w.common, run, pinned_state.as_path(), None);
    }
    if action == "replaced_archived" {
        body["archive"] = json!(target.to_string_lossy());
        if let Ok(afd) = rustix::fs::open(
            &archive,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::DIRECTORY
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        ) && rustix::fs::fsync(&afd).is_err()
            && !pending.iter().any(|p| p == "stale_files")
        {
            pending.push("stale_files".to_owned());
        }
    }
    if !pending.is_empty() {
        let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
        return accepted_pending_outcome(
            &w.common,
            run,
            Some(action),
            Some(&[]),
            Some(released),
            vals,
            budget_dl,
        );
    }
    attach_guarantee(&mut body, &w.common, run);
    Ok((line(&body), 0))
}

/// `abort` of a run whose path has a replaced component (design G44,
/// §32.x `fix/1a-runtime-replaced-symlink`): nothing behind it is opened —
/// no lock, no ledger. The claim is released; the replaced entry itself (a
/// link object, its target untouched) is renamed into the archive when it
/// is the run's own directory or, for a shared `runs/`·runtime root, when no
/// other claim remains after this release.
fn abort_path_replaced(w: &Where, run: &str, replaced: &af_install::active::Replaced) -> Outcome {
    use af_install::active::Scope;
    let released = claim::release(&w.leader, run)
        .map_err(|e| (format!("cannot release the claim: {e}"), 1))?;
    let link_target = replaced
        .link
        .as_ref()
        .map(|p| p.to_string_lossy().into_owned());
    let mut body = json!({"run": run, "appended": [], "claim_released": released,
                          "replaced": replaced.path.to_string_lossy(), "link_target": link_target});
    if replaced.scope.shared() && other_claims(&w.leader, run) {
        body["action"] = json!("replaced_released");
        attach_guarantee(&mut body, &w.common, run);
        return Ok((line(&body), 0));
    }
    let (dest, prefix) = match replaced.scope {
        Scope::Run => (
            w.common.join("agent-flow").join("archive").join("replaced"),
            format!("{run}-"),
        ),
        Scope::Runs => (
            w.common.join("agent-flow").join("archive").join("replaced"),
            "runs-".to_owned(),
        ),
        Scope::Root => (w.common.clone(), "agent-flow.replaced-".to_owned()),
    };
    match archive_entry(&w.common, replaced.scope, run, &prefix) {
        Ok(Some(name)) => {
            body["action"] = json!("replaced_archived");
            body["archive"] = json!(dest.join(name).to_string_lossy());
            if replaced.scope == Scope::Root {
                body["hint"] = json!(
                    "the runtime root held the installation (kit/) and went with the link — run `af install` from the origin"
                );
            }
        }
        Ok(None) => body["action"] = json!("already_archived"),
        Err(e) => {
            return Err((
                format!(
                    "cannot move {} into the archive: {e} — the claim was released; run `af abort --run {run}` again",
                    replaced.path.display()
                ),
                1,
            ));
        }
    }
    attach_guarantee(&mut body, &w.common, run);
    Ok((line(&body), 0))
}

/// Whether a claim other than `run`'s remains.
fn other_claims(leader: &Path, run: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(leader.join(".agent-flow").join("runs")) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| name != run && !name.starts_with('.'))
            && std::fs::symlink_metadata(entry.path().join("active")).is_ok()
    })
}

/// Rename the replaced entry (never followed: directory fds `O_NOFOLLOW`,
/// `RENAME_NOREPLACE`) to `<prefix><n>`; `None` when it is already gone.
fn archive_entry(
    common: &Path,
    scope: af_install::active::Scope,
    run: &str,
    prefix: &str,
) -> io::Result<Option<String>> {
    use af_install::active::Scope;
    use rustix::fs::{Mode, OFlags, RenameFlags, mkdirat, openat, renameat_with};
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let base = rustix::fs::open(common, flags, Mode::empty())?;
    let sub = |dir: &std::os::fd::OwnedFd,
               name: &str,
               create: bool|
     -> io::Result<std::os::fd::OwnedFd> {
        if create {
            match mkdirat(dir, name, Mode::from_raw_mode(0o700)) {
                Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                Err(errno) => return Err(errno.into()),
            }
        }
        Ok(openat(dir, name, flags, Mode::empty())?)
    };
    let (source, entry, dest) = match scope {
        Scope::Root => (base.try_clone()?, "agent-flow".to_owned(), base),
        Scope::Runs | Scope::Run => {
            let root = sub(&base, "agent-flow", false)?;
            let archive = sub(&root, "archive", true)?;
            let dest = sub(&archive, "replaced", true)?;
            if scope == Scope::Runs {
                (root, "runs".to_owned(), dest)
            } else {
                (sub(&root, "runs", false)?, run.to_owned(), dest)
            }
        }
    };
    let mut n = 1u64;
    loop {
        let name = format!("{prefix}{n}");
        match renameat_with(
            &source,
            entry.as_str(),
            &dest,
            name.as_str(),
            RenameFlags::NOREPLACE,
        ) {
            Ok(()) => {
                let _ = rustix::fs::fsync(&dest);
                let _ = rustix::fs::fsync(&source);
                return Ok(Some(name));
            }
            Err(rustix::io::Errno::EXIST) => n += 1,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(errno) => return Err(errno.into()),
        }
    }
}

/// `abort [--run <id>]` (design §6·§14.1). From the leader any run of the
/// repository; from a linked checkout only the run its ledger allocates
/// (#371·#372, INV-8). A damaged ledger is never modified (INV-6): its bytes
/// are kept beside it and sealed into the archive, and the sidecar terminal
/// marker `aborted.json` is written. All under the run lock. A ledger name that
/// is not a regular file gets the marker only (`abort_unreadable_ledger`).
pub fn abort_cmd_with_opts(
    sel: &Select,
    cause: Option<&str>,
    deadline: Option<std::time::Instant>,
) -> Outcome {
    abort_cmd_with_opts_with_owner(sel, cause, deadline, false)
}

pub(crate) fn abort_cmd_with_opts_with_owner(
    sel: &Select,
    cause: Option<&str>,
    deadline: Option<std::time::Instant>,
    allow_owned_start: bool,
) -> Outcome {
    #[cfg(target_os = "macos")]
    principal::refuse_joined_control_abort()?;
    // Step 0 (CONTRACTS.md §6.4): ignore SIGPIPE & SIGHUP and establish single absolute
    // budget deadline BEFORE any run lookup, journal, or cleanup side effect (`#51` B2).
    let diag_start = crate::diag::monotonic_ns();
    af_sandbox::ignore_sigpipe_and_sighup();
    let budget_dl =
        deadline.unwrap_or_else(|| std::time::Instant::now() + std::time::Duration::from_secs(20));
    crate::seams::fault("abort.start")?;

    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = resolve(&w, &views, sel, true)?.expect("required");
    let foreign = || {
        Err((
            format!(
                "run {run} is not the run of this checkout ({}); abort it from the leader checkout {} — \
                 nothing was written",
                w.location.top.display(),
                w.leader.display()
            ),
            2,
        ))
    };
    if w.location.linked
        && runsel::by_checkout(&views, &w.location.top).is_none_or(|v| v.run != run)
    {
        return foreign();
    }
    let intent_error = |e: io::Error| -> Outcome {
        if e.kind() != io::ErrorKind::TimedOut {
            return Err((format!("cannot publish abort.intent: {e}"), 1));
        }
        if !crate::scope::run_is_best_effort(&w.common, Some(&run)) {
            return Err((format!("busy: {e}"), 3));
        }
        Ok((
            line(&json!({
                "accepted": false,
                "run": run,
                "error": "busy",
                "message": e.to_string(),
                "guarantee": "best_effort",
            })),
            3,
        ))
    };
    let replaced = af_install::active::replaced(&w.common.join("agent-flow"), &run);
    let caller_by = principal::derive_scoped(Some(&w.common), Some(&run))
        .kind()
        .to_owned();
    let abort_cause = match cause {
        Some("hold") => af_core::record::AbortCause::Hold,
        _ => af_core::record::AbortCause::User,
    };

    // CONTRACTS.md §3.5, §4.3, §5.3, INV-8: check caller owning run via kernel cgroups BEFORE
    // any host recovery or `abort.intent` publish (`#83` B4). Cross-run, role, unowned, or
    // unresolvable scopes MUST refuse with exit 2 and ZERO writes.
    let caller = if replaced.is_some() {
        principal::caller_scope_for_replaced_run(Some(&w.common))
    } else {
        principal::caller_scope(Some(&w.common), Some(&run))
    };
    let in_scope_owned = match caller {
        principal::CallerScope::Outside => false,
        principal::CallerScope::Run(caller_run) => {
            if caller_run != run {
                return Err((
                    format!(
                        "conflict_state: caller runs inside run {caller_run} scope and does not own run {run} — nothing was written"
                    ),
                    2,
                ));
            }
            true
        }
        principal::CallerScope::Start(_) if allow_owned_start => true,
        principal::CallerScope::Start(_) | principal::CallerScope::UnownedOrError => {
            return Err((
                format!(
                    "conflict_state: caller scope does not own run {run} — nothing was written"
                ),
                2,
            ));
        }
    };
    if in_scope_owned {
        match RunDir::open(&w.common, &run) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                return Err((format!("no such run: {run}"), 2));
            }
            Err(e) => return Err((format!("cannot open run {run}: {e}"), 1)),
        }
        let mut pending = vec!["promote"];
        if !crate::seams::disabled("intent") {
            let pub_res = match crate::scope::publish_abort_intent_with_opts_status(
                &w.common,
                &run,
                abort_cause,
                Some(&caller_by),
                Some(budget_dl),
            ) {
                Ok(result) => result,
                Err(error) => return intent_error(error),
            };
            if !pub_res.durable {
                pending.push("intent_durability");
            }
        }
        let recovery = if crate::scope::has_live_supervisor(&w.common, &run) {
            vec!["supervisor"]
        } else {
            vec!["next_af_call"]
        };
        let mut body = json!({
            "accepted": true,
            "run": run,
            "pending": pending,
            "recovery": recovery,
        });
        attach_guarantee(&mut body, &w.common, &run);
        return Ok((line(&body), 4));
    }

    // A replaced path component (G44): never followed, never locked.
    if let Some(replaced) = replaced {
        if w.location.linked {
            return foreign();
        }
        return abort_path_replaced(&w, &run, &replaced);
    }
    // An interrupted start before its genesis (§6·§14.1 v2.10.11, also a run
    // directory without a ledger — Codex 4): abort closes its journal.
    let ledger = w
        .common
        .join("agent-flow")
        .join("runs")
        .join(&run)
        .join("ledger.jsonl");
    // K7 pre-genesis S5 protection (#114 #1): if `run` belongs to a `start.requested` entry
    // in `control.jsonl` and genesis does not exist yet, NEVER bypass §3.5 via bare
    // `close_start_journal()` — delegate to `abort_request::run_with_deadline`!
    if std::fs::symlink_metadata(&ledger).is_err() {
        match crate::control::find_request_id_for_run(&w.common, &run) {
            Ok(Some(req_id)) => {
                return crate::abort_request::run_with_deadline(
                    &AbortOpts {
                        select: Select::default(),
                        request: Some(req_id),
                        origin: None,
                        cause: cause.map(str::to_owned),
                        budget: None,
                        request_guard: false,
                    },
                    budget_dl,
                );
            }
            Ok(None) => {}
            Err(e) if crate::journal::exists(&w.common, &run) => {
                return Err((format!("control_ledger: {e}"), 1));
            }
            Err(_) => {}
        }
    }
    if crate::journal::exists(&w.common, &run) && std::fs::symlink_metadata(&ledger).is_err() {
        if w.location.linked {
            return foreign();
        }
        // Decided again under the creation lock (Codex 3): a start of this
        // run still writing finishes first; if it committed, the run is
        // aborted below like any other.
        if let Some(body) = close_start_journal(&w, &run, budget_dl)? {
            let mut body = body;
            if body["action"].as_str() == Some("start_journal_closed") {
                attach_guarantee(&mut body, &w.common, &run);
                return Ok((line(&body), 0));
            }
            return accepted_pending_outcome(
                &w.common,
                &run,
                body["action"].as_str(),
                Some(&[]),
                None,
                vec![json!("start_journal")],
                budget_dl,
            );
        }
    }
    let dir = match RunDir::open(&w.common, &run) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if w.location.linked {
                return foreign();
            }
            if !claim::exists(&w.leader, &run) {
                return Err((format!("no such run: {run}"), 2));
            }
            let released = claim::release(&w.leader, &run)
                .map_err(|e| (format!("cannot release the claim: {e}"), 1))?;
            let mut body = json!({"run": run, "action": "claim_released", "appended": [], "claim_released": released});
            attach_guarantee(&mut body, &w.common, &run);
            return Ok((line(&body), 0));
        }
        Err(e) => return Err((format!("cannot open run {run}: {e}"), 1)),
    };
    let run_path = w.common.join("agent-flow").join("runs").join(&run);

    let mut pending: Vec<String> = Vec::new();
    // Step 1 (CONTRACTS.md §6.4): spawn detached run guard + arm OS timer before publishing intent.
    // Unscoped non-regular ledgers (directory/symlink/fifo) write `aborted.json` synchronously;
    // skipping guard creation avoids leaving `guard.lock` without ever unlinking a lock inode.
    let unscoped_non_regular =
        dir.ledger_not_regular().ok().flatten().is_some() && !dir.has("scope.json");
    if !unscoped_non_regular && std::time::Instant::now() < budget_dl {
        let guard_dl = budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(2));
        let _ = crate::reconcile::ensure_run_guard(&w.leader, &w.common, &run, guard_dl, true);
        let _ = crate::reconcile::arm_os_timer_with_deadline(
            &w.leader, &w.common, &run, budget_dl, false,
        );
    }
    crate::seams::fault("abort.guard")?;

    let intent_published = !crate::seams::disabled("intent");
    if intent_published {
        let pub_res = match crate::scope::publish_abort_intent_with_opts_status(
            &w.common,
            &run,
            abort_cause,
            Some(&caller_by),
            Some(budget_dl),
        ) {
            Ok(result) => result,
            Err(error) => return intent_error(error),
        };
        if !pub_res.durable {
            pending.push("intent_durability".to_owned());
        }
        if pub_res.post_publish_err.is_some() {
            pending.push("promote".to_owned());
            let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
            return accepted_pending_outcome(&w.common, &run, None, None, None, vals, budget_dl);
        }
    }

    // Shared helper to return 4 or try shared `reconcile_one_run` if budget remains after a post-publish failure (#51 M1, #69 M4).
    let step5_fail_or_reconcile = |pending_list: &mut Vec<String>,
                                   reason_item: &str,
                                   err_msg: String,
                                   err_code: u8|
     -> Outcome {
        if !intent_published {
            return Err((err_msg, err_code));
        }
        if std::time::Instant::now() < budget_dl {
            let mut rec_done = Vec::new();
            let mut rec_pending = Vec::new();
            let final_desired = crate::reconcile::reconcile_one_run_no_actor_cleanup(
                &w.leader,
                &w.common,
                &run,
                false,
                budget_dl,
                &mut rec_done,
                &mut rec_pending,
            );
            let mut all_pending: Vec<Value> = pending_list.iter().map(|s| json!(s)).collect();
            all_pending.extend(rec_pending);
            if final_desired == "aborted" {
                crate::reconcile::cleanup_converged_abort_actors_for_abort(
                    &w.common,
                    &run,
                    budget_dl,
                    &mut all_pending,
                );
            }
            if all_pending.is_empty() && final_desired == "aborted" {
                let mut body = json!({
                    "run": run,
                    "action": "already_ended",
                    "appended": Vec::<u64>::new(),
                    "claim_released": !claim::exists(&w.leader, &run),
                });
                attach_guarantee(&mut body, &w.common, &run);
                return Ok((line(&body), 0));
            } else if !all_pending.iter().any(|p| {
                p.as_str() == Some(reason_item)
                    || p.get("what").and_then(Value::as_str) == Some(reason_item)
            }) {
                all_pending.push(json!(reason_item));
            }
            return accepted_pending_outcome(
                &w.common,
                &run,
                None,
                None,
                None,
                all_pending,
                budget_dl,
            );
        }
        if !pending_list.iter().any(|x| x == reason_item) {
            pending_list.push(reason_item.to_owned());
        }
        let vals: Vec<Value> = pending_list.drain(..).map(Value::String).collect();
        accepted_pending_outcome(&w.common, &run, None, None, None, vals, budget_dl)
    };

    if std::time::Instant::now() >= budget_dl {
        if !intent_published {
            return Err((format!("busy: abort budget exceeded for run {run}"), 3));
        }
        pending.push("promote".to_owned());
        let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
        return accepted_pending_outcome(&w.common, &run, None, None, None, vals, budget_dl);
    }

    // Step 3: best-effort lockless pre-record freeze+kill.
    // `freeze_nowait()` + `abort.frozen` stay active so fault tests simulating a frozen-no-intent
    // abort continue to freeze at `abort.frozen`; when `intent` is disabled, thaw and skip
    // `kill_scope` so worker members remain alive per M0.md L341.
    if !crate::seams::disabled("pre_record_kill")
        && let crate::scope::RunScopeLookup::Active { scope: pre_sc, .. } =
            crate::scope::lookup_run_scope(&w.common, &run)
    {
        let _ = crate::scope::freeze_scope(&pre_sc, &w.common, &run);
        if let Err((msg, code)) = crate::seams::fault("abort.frozen") {
            return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
        }
        if !intent_published {
            let _ = crate::scope::thaw_scope(&pre_sc, &w.common, &run);
        } else if std::time::Instant::now() < budget_dl {
            let kill_dl =
                budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5));
            let _ = crate::scope::kill_scope(&pre_sc, &w.common, &run, kill_dl);
            if let Err((msg, code)) = crate::seams::fault("abort.killed") {
                return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
            }
            if let Err((msg, code)) = crate::seams::fault("reconcile.killed") {
                return step5_fail_or_reconcile(&mut pending, "rmdir", msg, code);
            }
        }
    } else if !crate::seams::disabled("pre_record_kill")
        && let crate::scope::RunScopeLookup::ActiveGradeC { .. } =
            crate::scope::lookup_run_scope(&w.common, &run)
    {
        if !intent_published {
            let _ = crate::scope::freeze_grade_c_run(&w.common, &run, budget_dl);
            if let Err((msg, code)) = crate::seams::fault("abort.frozen") {
                return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
            }
            let _ = crate::scope::thaw_grade_c_run(&w.common, &run, budget_dl);
        } else if std::time::Instant::now() < budget_dl {
            let kill_dl =
                budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5));
            if let Err((msg, code)) =
                crate::scope::kill_grade_c_run_for_abort(&w.common, &run, kill_dl)
            {
                return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
            }
            if let Err((msg, code)) = crate::seams::fault("abort.killed") {
                return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
            }
            if let Err((msg, code)) = crate::seams::fault("reconcile.killed") {
                return step5_fail_or_reconcile(&mut pending, "rmdir", msg, code);
            }
        }
    }

    if intent_published && std::time::Instant::now() < budget_dl {
        crate::managed::abort_stop_until(&run, budget_dl);
    }
    if std::time::Instant::now() >= budget_dl {
        if !intent_published {
            return Err((format!("busy: abort budget exceeded for run {run}"), 3));
        }
        pending.push("promote".to_owned());
        let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
        return accepted_pending_outcome(&w.common, &run, None, None, None, vals, budget_dl);
    }
    let lock_wait = budget_dl
        .saturating_duration_since(std::time::Instant::now())
        .min(std::time::Duration::from_secs(5));
    let lock = match dir.lock_timeout_or_kill_holder(lock_wait, budget_dl) {
        Ok(lock) => lock,
        Err(e) => {
            if af_install::status::lock_replaced(&run_path) {
                return abort_replaced(
                    &w,
                    &run,
                    &dir,
                    &run_path,
                    pending,
                    intent_published,
                    budget_dl,
                );
            }
            if !intent_published && e.kind() == io::ErrorKind::TimedOut {
                return Err((format!("busy: timed out waiting for run {run} lock"), 3));
            }
            if intent_published {
                if e.kind() == io::ErrorKind::TimedOut {
                    pending.push("lock_holder".to_owned());
                } else {
                    pending.push("promote".to_owned());
                }
                let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                return accepted_pending_outcome(
                    &w.common, &run, None, None, None, vals, budget_dl,
                );
            }
            return Err((
                format!("run lock: {e} — nothing was changed; run `af abort --run {run}` again"),
                1,
            ));
        }
    };
    if let Err((msg, code)) = crate::seams::fault("abort.locked") {
        drop(lock);
        return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
    }

    // Resolve and open scope STRICTLY under `run.lock`.
    let scope_lookup = crate::scope::lookup_run_scope(&w.common, &run);

    // CONTRACTS.md §2.4 rule 1 (#69 M5): check `aborted.json` FIRST under `run.lock`,
    // BEFORE reading `ledger.jsonl`, so an existing `aborted.json` still converges cleanup
    // even when `ledger.jsonl` is EACCES or non-regular.
    let aborted_marker = match dir.aborted_marker_for_recovery() {
        Ok(marker) => marker,
        Err(e) => {
            drop(lock);
            return step5_fail_or_reconcile(
                &mut pending,
                "ledger_unreadable",
                format!("cannot read aborted.json: {e}"),
                1,
            );
        }
    };

    let mut ledger_records: Vec<Record> = Vec::new();
    let mut readable_ledger = false;
    let mut appended = Vec::new();
    let mut archive = None;
    let freeze_dl = budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5));

    let action = if aborted_marker == scope::AbortedMarker::Valid {
        if let Err(_why) = crate::leader_ff::reconcile_pending_for_run_until(
            &w.common,
            &run,
            false,
            Some(budget_dl),
        ) {
            pending.push("promote".to_owned());
        }
        if let Ok(None) = dir.ledger_not_regular()
            && let Ok(bytes) = dir.read_ledger()
        {
            let read = af_core::read(&bytes, &run);
            if read.error.is_none() {
                ledger_records = read.ledger.records;
                readable_ledger = true;
            }
        }
        "already_aborted"
    } else {
        match dir.ledger_not_regular() {
            Ok(Some(unreadable)) => {
                return abort_unreadable_ledger(
                    &w,
                    &run,
                    &dir,
                    lock,
                    unreadable,
                    &scope_lookup,
                    pending,
                    intent_published,
                    budget_dl,
                );
            }
            Ok(None) => {}
            Err(e) => {
                let (_, mut leaf_items) = crate::scope::confirm_empty_under_lock(
                    &scope_lookup,
                    &w.common,
                    &run,
                    budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5)),
                );
                drop(lock);
                if intent_published {
                    pending.push("ledger_unreadable".to_owned());
                    pending.append(&mut leaf_items);
                    let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                    return accepted_pending_outcome(
                        &w.common, &run, None, None, None, vals, budget_dl,
                    );
                }
                return Err((format!("cannot read ledger: {e}"), 1));
            }
        }
        let bytes = match dir.read_ledger() {
            Ok(b) => b,
            Err(e) => {
                let (_, mut leaf_items) = crate::scope::confirm_empty_under_lock(
                    &scope_lookup,
                    &w.common,
                    &run,
                    budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5)),
                );
                drop(lock);
                if intent_published {
                    pending.push("ledger_unreadable".to_owned());
                    pending.append(&mut leaf_items);
                    let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                    return accepted_pending_outcome(
                        &w.common, &run, None, None, None, vals, budget_dl,
                    );
                }
                return Err((format!("cannot read ledger: {e}"), 1));
            }
        };
        let read = af_core::read(&bytes, &run);
        if read.error.is_some() {
            let frozen_ok = match crate::scope::confirm_frozen_for_abort(
                &scope_lookup,
                &w.common,
                &run,
                freeze_dl,
            ) {
                Ok(v) => v,
                Err((msg, code)) => {
                    drop(lock);
                    return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
                }
            };
            if !frozen_ok {
                let empty_dl =
                    budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5));
                let (_, mut leaf_items) = crate::scope::confirm_empty_under_lock(
                    &scope_lookup,
                    &w.common,
                    &run,
                    empty_dl,
                );
                drop(lock);
                if !intent_published {
                    return Err((
                        "busy: scope did not confirm frozen within budget".to_owned(),
                        3,
                    ));
                }
                pending.push("promote".to_owned());
                pending.append(&mut leaf_items);
                let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                return accepted_pending_outcome(
                    &w.common, &run, None, None, None, vals, budget_dl,
                );
            }
            if let Err(_why) = crate::leader_ff::reconcile_pending_for_run_until(
                &w.common,
                &run,
                false,
                Some(budget_dl),
            ) {
                pending.push("promote".to_owned());
            }
            match seal_and_write_corrupt_aborted_marker(&w.common, &run, &dir, &lock, &bytes, &read)
            {
                Ok(sealed) => {
                    archive = sealed;
                    "marker_written"
                }
                Err(msg) => {
                    drop(lock);
                    return step5_fail_or_reconcile(&mut pending, "promote", msg, 1);
                }
            }
        } else if runsel::ended(&read.ledger.records) {
            readable_ledger = true;
            ledger_records = read.ledger.records;
            let is_done = ledger_records
                .iter()
                .any(|r| matches!(r.payload, af_core::record::Payload::RunDone(_)));
            if let Err(_why) = crate::leader_ff::reconcile_pending_for_run_until(
                &w.common,
                &run,
                is_done,
                Some(budget_dl),
            ) {
                pending.push(if is_done {
                    "stale_files".to_owned()
                } else {
                    "promote".to_owned()
                });
            }
            if is_done {
                "already_done"
            } else {
                "already_ended"
            }
        } else {
            readable_ledger = true;
            ledger_records = read.ledger.records.clone();
            let principal = principal::of_run_scoped(Some(&w.common), Some(&run), &ledger_records);
            let frozen_ok = match crate::scope::confirm_frozen_for_abort(
                &scope_lookup,
                &w.common,
                &run,
                freeze_dl,
            ) {
                Ok(v) => v,
                Err((msg, code)) => {
                    drop(lock);
                    return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
                }
            };
            if !frozen_ok {
                drop(lock);
                if !intent_published {
                    return Err((
                        "busy: scope did not confirm frozen within budget".to_owned(),
                        3,
                    ));
                }
                pending.push("promote".to_owned());
                let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                return accepted_pending_outcome(
                    &w.common, &run, None, None, None, vals, budget_dl,
                );
            }
            if let Err(_why) = crate::leader_ff::reconcile_pending_for_run_until(
                &w.common,
                &run,
                false,
                Some(budget_dl),
            ) {
                // #70 M2: do NOT let leader_ff rollback error wedge recording `run.aborted`.
                pending.push("promote".to_owned());
            }
            let baseline_compat = crate::scope::kit_lacks_afdesk_cap(&w.common);
            let has_afdesk_ctx = !matches!(dir.has_checked("scope.json"), Ok(false))
                || read.ledger.records.iter().any(|r| {
                    matches!(
                        &r.payload,
                        af_core::record::Payload::RunCreated(c)
                            if c.origin.is_some() || c.request_id.is_some()
                    )
                });
            match dir.append_locked(
                &lock,
                aborted_record(&run, principal, cause, has_afdesk_ctx, baseline_compat),
                read.ledger.tail_hash(),
            ) {
                Ok(seq) => {
                    appended.push(seq);
                    if let Err((msg, code)) = crate::seams::fault("abort.recorded") {
                        drop(lock);
                        return step5_fail_or_reconcile(&mut pending, "promote", msg, code);
                    }
                    "recorded"
                }
                Err(AppendError::Conflict) | Err(AppendError::AbortedIntent) => {
                    drop(lock);
                    return step5_fail_or_reconcile(
                        &mut pending,
                        "promote",
                        "the ledger changed under the run lock; nothing appended".to_owned(),
                        1,
                    );
                }
                Err(AppendError::Io(e)) => {
                    drop(lock);
                    return step5_fail_or_reconcile(
                        &mut pending,
                        "promote",
                        format!("cannot append: {e}"),
                        1,
                    );
                }
                Err(AppendError::DurabilityPending(e)) => {
                    if dir.confirm_durable(&lock).is_ok() {
                        "recorded"
                    } else {
                        drop(lock);
                        return step5_fail_or_reconcile(
                            &mut pending,
                            "stale_files",
                            format!("cannot sync ledger directory after run.aborted: {e}"),
                            1,
                        );
                    }
                }
            }
        }
    };

    if aborted_marker == scope::AbortedMarker::Invalid
        && matches!(action, "already_ended" | "recorded")
        && let Err(msg) = repair_recorded_abort_marker(&dir, &lock)
    {
        drop(lock);
        return step5_fail_or_reconcile(&mut pending, "promote", msg, 1);
    }

    // Confirm `populated 0` under `run.lock` across ALL branches.
    let (empty_confirmed, mut leaf_items) = crate::scope::confirm_empty_under_lock(
        &scope_lookup,
        &w.common,
        &run,
        budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5)),
    );
    pending.append(&mut leaf_items);

    let released = if empty_confirmed {
        match claim::release(&w.leader, &run) {
            Ok(released) => {
                if released && let Err((msg, code)) = crate::seams::fault("reconcile.claim") {
                    drop(lock);
                    return step5_fail_or_reconcile(&mut pending, "claim", msg, code);
                }
                released
            }
            Err(e) => {
                if intent_published {
                    pending.push("claim".to_owned());
                    false
                } else {
                    return Err((format!("cannot release the claim: {e}"), 1));
                }
            }
        }
    } else {
        if claim::exists(&w.leader, &run) {
            pending.push("claim".to_owned());
        }
        false
    };
    let mut budget_orphans_ok = true;
    if readable_ledger
        && let Err(e) = crate::review::end_budget_orphans_until(
            &dir,
            &w.common,
            &lock,
            &ledger_records,
            &run,
            "abort",
            empty_confirmed,
            Some(budget_dl),
        )
    {
        budget_orphans_ok = false;
        if intent_published {
            // Once abort.intent is published, NEVER discard acceptance with exit 2 (`#51` M4).
            pending.push("verify_dir".to_owned());
        } else {
            drop(lock);
            return Err(e);
        }
    }
    drop(lock);

    // Step 6: delegate Steps 3–8 cleanly to shared post-lock reconciliation bounded by `budget_dl` (`#51` M1).
    if empty_confirmed
        && !readable_ledger
        && matches!(scope_lookup, crate::scope::RunScopeLookup::Unscoped)
    {
        let reviewers = crate::review::end_reviewers_by_id_until(Some(&w.common), &run, budget_dl);
        let mut dummy = json!({});
        finish_unreadable_run_cleanup(Some(&w.common), &run, &mut dummy, &reviewers);
        if !reviewers.unconfirmed.is_empty() {
            budget_orphans_ok = false;
            pending.push("verify_dir".to_owned());
        }
    }
    let mut rec_done = Vec::new();
    let mut pending_structured: Vec<Value> = Vec::new();
    crate::reconcile::finish_aborted_post_lock(
        &w.leader,
        &w.common,
        &run,
        &scope_lookup,
        &ledger_records,
        budget_dl,
        empty_confirmed && budget_orphans_ok,
        empty_confirmed,
        pending.is_empty(),
        true,
        &mut rec_done,
        &mut pending_structured,
    );
    let journal_closed = rec_done.iter().any(|s| s == "start_journal");

    let mut all_pending: Vec<Value> = pending.iter().map(|s| json!(s)).collect();
    all_pending.extend(pending_structured);
    crate::reconcile::cleanup_converged_abort_actors_for_abort(
        &w.common,
        &run,
        budget_dl,
        &mut all_pending,
    );
    let kit = kit_record();
    let state_diag =
        crate::diag_state::diagnose_run_state(&w.common, &run, None, None, None, !readable_ledger);
    crate::diag::emit_state_diagnosis(
        &w.common,
        kit.as_ref(),
        &run,
        state_diag,
        crate::diag::monotonic_ns().saturating_sub(diag_start),
    );
    if !all_pending.is_empty() {
        return accepted_pending_outcome(
            &w.common,
            &run,
            Some(action),
            Some(&appended),
            Some(released),
            all_pending,
            budget_dl,
        );
    }
    if action == "already_done" {
        let mut body = json!({"already": "done"});
        if cfg!(target_os = "macos") && crate::scope::run_is_grade_d(&w.common, &run) {
            body["guarantee"] = json!("best_effort");
        }
        return Ok((line(&body), 0));
    }
    let mut body = json!({
        "run": run,
        "action": action,
        "appended": appended,
        "claim_released": released,
    });
    if journal_closed {
        body["start_journal"] = json!("closed");
    }
    if action == "marker_written" {
        // The sealed archive of a damaged ledger (`null`: no state root).
        body["archive"] = json!(archive.map(|p| p.to_string_lossy().into_owned()));
    }
    if is_best_effort_scope(&scope_lookup) {
        body["guarantee"] = json!("best_effort");
    } else {
        attach_guarantee(&mut body, &w.common, &run);
    }
    Ok((line(&body), 0))
}

/// Unified corrupt/schema-ahead ledger archival, sealing, and `aborted.json` marker
/// writer shared by `af abort`, `reconcile`, and `promote` (CONTRACTS.md §6.2(2)(a), #130 M3).
pub(crate) fn seal_and_write_corrupt_aborted_marker(
    common: &Path,
    run: &str,
    dir: &RunDir,
    lock: &RunLock,
    bytes: &[u8],
    read: &af_core::ledger::Read,
) -> Result<Option<PathBuf>, String> {
    if dir
        .aborted_marker_for_recovery()
        .map_err(|e| format!("cannot read aborted.json: {e}"))?
        == scope::AbortedMarker::Valid
    {
        return Ok(None);
    }
    match dir.read_sidecar("ledger.corrupt.jsonl") {
        Ok(Some(archived)) if archived == bytes => {}
        Ok(Some(_)) => return Err("ledger.corrupt.jsonl does not match the ledger".to_owned()),
        Ok(None) => dir
            .write_sidecar(lock, "ledger.corrupt.jsonl", bytes)
            .map_err(|e| format!("cannot archive the ledger: {e}"))?,
        Err(e) => return Err(format!("cannot read ledger.corrupt.jsonl: {e}")),
    }
    let kind = match read.error {
        Some(af_core::ReadError::SchemaAhead { .. }) => "schema_ahead",
        _ => "corrupt",
    };
    let sealed = seal_archive(
        common,
        run,
        bytes,
        kind,
        read.ledger.tail_hash(),
        read.ledger.records.len(),
    )
    .map_err(|e| {
        format!(
            "cannot seal the archive of run {run}: {e} — nothing was aborted; fix the state root \
             and run `af abort --run {run}` again"
        )
    })?;
    let marker = aborted_marker(
        run,
        &EndedLedger {
            last_valid_hash: Some(read.ledger.tail_hash()),
            valid_records: read.ledger.records.len(),
            kind,
            archive: Some("ledger.corrupt.jsonl"),
            sealed: Some(&sealed),
            unreadable: None,
        },
    );
    dir.write_sidecar(lock, "aborted.json", line(&marker).as_bytes())
        .map_err(|e| format!("cannot write aborted.json: {e}"))?;
    Ok(Some(sealed))
}

/// The sidecar terminal marker `aborted.json` (§14.1): the one construction of
/// both `abort` branches that end a run whose ledger cannot be replayed (a
/// damaged chain, a ledger name that is not a regular file), so their fields
/// cannot diverge.
struct EndedLedger<'a> {
    last_valid_hash: Option<&'a str>,
    valid_records: usize,
    kind: &'a str,
    /// The sealed copy kept beside the ledger and in the archive (`None`: nothing was copied).
    archive: Option<&'a str>,
    sealed: Option<&'a Path>,
    /// `directory|symlink|fifo|socket|device`: what the ledger name is.
    unreadable: Option<&'a str>,
}

fn aborted_marker(run: &str, ended: &EndedLedger<'_>) -> Value {
    let mut marker = json!({
        "run": run,
        "last_valid_hash": ended.last_valid_hash,
        "valid_records": ended.valid_records,
        "kind": ended.kind,
        "corrupt": ended.kind == "corrupt",
        "archive": ended.archive,
        "sealed": ended.sealed.map(|p| p.to_string_lossy().into_owned()),
        "ts": crate::now_rfc3339(),
    });
    if let Some(kind) = ended.unreadable {
        marker["unreadable"] = json!(kind);
    }
    marker
}

pub(crate) fn repair_recorded_abort_marker(dir: &RunDir, lock: &RunLock) -> Result<(), String> {
    let bytes = dir
        .read_ledger()
        .map_err(|e| format!("cannot read ledger: {e}"))?;
    let read = af_core::read(&bytes, dir.run());
    let terminal = read
        .ledger
        .records
        .last()
        .filter(|r| matches!(r.payload, Payload::RunAborted(_)))
        .filter(|_| read.error.is_none())
        .ok_or_else(|| {
            "cannot repair aborted.json without a valid run.aborted record".to_owned()
        })?;
    let marker = aborted_marker(
        dir.run(),
        &EndedLedger {
            last_valid_hash: Some(&terminal.hash),
            valid_records: read.ledger.records.len(),
            kind: "aborted",
            archive: None,
            sealed: None,
            unreadable: None,
        },
    );
    dir.write_sidecar(lock, "aborted.json", line(&marker).as_bytes())
        .map_err(|e| format!("cannot write aborted.json: {e}"))
}

/// Clean verify directories for unreadable ledgers after reviewers were ended.
fn finish_unreadable_run_cleanup(
    common: Option<&Path>,
    run: &str,
    body: &mut Value,
    reviewers: &crate::review::ReviewersEnded,
) {
    let pin = match common {
        Some(c) => crate::scope::read_pinned_state_root_strict(c, run),
        None => crate::scope::PinnedStateRoot::Unscoped,
    };
    finish_unreadable_run_cleanup_with_pin(&pin, run, body, reviewers);
}

fn finish_unreadable_run_cleanup_with_pin(
    pin: &crate::scope::PinnedStateRoot,
    run: &str,
    body: &mut Value,
    reviewers: &crate::review::ReviewersEnded,
) {
    verify::remove_ended_run_dirs_by_id_with_pin(pin, run, &reviewers.unconfirmed);
    body["workers"] = json!("unknown");
    if let Some(state) = reviewers.state() {
        body["reviewers"] = json!(state);
    }
    if !reviewers.unconfirmed.is_empty() {
        eprintln!(
            "af: run {run}: a reviewer process could not be confirmed ended, so its PID receipt \
             was kept; run `af abort --run {run}` again"
        );
    }
    eprintln!(
        "af: run {run}: the ledger could not be read, so the end of its worker processes was not \
         confirmed; ending any process that remains is an environment action"
    );
}

/// `abort` of a run whose `ledger.jsonl` exists but is not a regular file
/// (§14.1 damaged-ledger terminal marker). Under the run lock, nothing is
/// read, copied or moved (INV-6): the sidecar `aborted.json` names the end
/// (`last_valid_hash`/`archive`/`sealed` null, `unreadable` = what the entry
/// is), the claim is released and a committed start journal is closed. Without
/// records the worker processes cannot be named, so their end is not confirmed
/// (`workers: "unknown"`); a reviewer is ended before the verify directories
/// whose owner is gone are removed ([`finish_unreadable_run_cleanup`]).
#[allow(clippy::too_many_arguments)]
fn abort_unreadable_ledger(
    w: &Where,
    run: &str,
    dir: &RunDir,
    lock: RunLock,
    unreadable: &str,
    scope_lookup: &crate::scope::RunScopeLookup,
    mut pending: Vec<String>,
    intent_published: bool,
    budget_dl: std::time::Instant,
) -> Outcome {
    let freeze_dl = budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5));
    if let Err(_why) =
        crate::leader_ff::reconcile_pending_for_run_until(&w.common, run, false, Some(budget_dl))
    {
        pending.push("promote".to_owned());
    }
    let has_marker = match dir.aborted_marker_for_recovery() {
        Ok(marker) => marker == scope::AbortedMarker::Valid,
        Err(e) => {
            drop(lock);
            if intent_published {
                pending.push("ledger_unreadable".to_owned());
                let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                return accepted_pending_outcome(&w.common, run, None, None, None, vals, budget_dl);
            }
            return Err((format!("cannot read aborted.json: {e}"), 1));
        }
    };
    let action = if has_marker {
        "already_aborted"
    } else {
        let frozen_ok =
            match crate::scope::confirm_frozen_for_abort(scope_lookup, &w.common, run, freeze_dl) {
                Ok(v) => v,
                Err((msg, code)) => {
                    drop(lock);
                    if intent_published {
                        pending.push("promote".to_owned());
                        let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                        return accepted_pending_outcome(
                            &w.common, run, None, None, None, vals, budget_dl,
                        );
                    }
                    return Err((msg, code));
                }
            };
        if !frozen_ok {
            drop(lock);
            if !intent_published {
                return Err((
                    "busy: scope did not confirm frozen within budget".to_owned(),
                    3,
                ));
            }
            pending.push("promote".to_owned());
            let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
            return accepted_pending_outcome(&w.common, run, None, None, None, vals, budget_dl);
        }
        let marker = aborted_marker(
            run,
            &EndedLedger {
                last_valid_hash: None,
                valid_records: 0,
                kind: "corrupt",
                archive: None,
                sealed: None,
                unreadable: Some(unreadable),
            },
        );
        if let Err(e) = dir.write_sidecar(&lock, "aborted.json", line(&marker).as_bytes()) {
            drop(lock);
            if intent_published {
                pending.push("promote".to_owned());
                let vals: Vec<Value> = pending.into_iter().map(Value::String).collect();
                return accepted_pending_outcome(&w.common, run, None, None, None, vals, budget_dl);
            }
            return Err((format!("cannot write aborted.json: {e}"), 1));
        }
        "marker_written"
    };
    let (empty_confirmed, mut leaf_items) = crate::scope::confirm_empty_under_lock(
        scope_lookup,
        &w.common,
        run,
        budget_dl.min(std::time::Instant::now() + std::time::Duration::from_secs(5)),
    );
    pending.append(&mut leaf_items);
    let released = if empty_confirmed {
        match claim::release(&w.leader, run) {
            Ok(r) => r,
            Err(e) => {
                if intent_published {
                    pending.push("claim".to_owned());
                    false
                } else {
                    return Err((format!("cannot release the claim: {e}"), 1));
                }
            }
        }
    } else {
        if claim::exists(&w.leader, run) {
            pending.push("claim".to_owned());
        }
        false
    };
    drop(lock);
    let mut reviewers_ok = true;
    let mut body =
        json!({"run": run, "action": action, "appended": [], "claim_released": released});
    if empty_confirmed {
        match scope_lookup {
            crate::scope::RunScopeLookup::Unscoped => {
                let reviewers =
                    crate::review::end_reviewers_by_id_until(Some(&w.common), run, budget_dl);
                finish_unreadable_run_cleanup(Some(&w.common), run, &mut body, &reviewers);
                if !reviewers.unconfirmed.is_empty() {
                    reviewers_ok = false;
                    pending.push("verify_dir".to_owned());
                }
            }
            _ => {
                body["workers"] = json!("unknown");
                eprintln!(
                    "af: run {run}: the ledger could not be read, so the end of its worker processes was not \
                     confirmed; ending any process that remains is an environment action"
                );
            }
        }
    }
    let mut rec_done = Vec::new();
    let mut pending_structured: Vec<Value> = Vec::new();
    crate::reconcile::finish_aborted_post_lock(
        &w.leader,
        &w.common,
        run,
        scope_lookup,
        &[],
        budget_dl,
        empty_confirmed && reviewers_ok,
        empty_confirmed,
        pending.is_empty(),
        true,
        &mut rec_done,
        &mut pending_structured,
    );
    if rec_done.iter().any(|s| s == "start_journal") {
        body["start_journal"] = json!("closed");
    }
    let mut all_pending: Vec<Value> = pending.iter().map(|s| json!(s)).collect();
    all_pending.extend(pending_structured);
    crate::reconcile::cleanup_converged_abort_actors_for_abort(
        &w.common,
        run,
        budget_dl,
        &mut all_pending,
    );
    if !all_pending.is_empty() {
        body["accepted"] = json!(true);
        body["pending"] = json!(all_pending);
        body["recovery"] = json!(recovery_list(&w.common, run, budget_dl));
        attach_guarantee(&mut body, &w.common, run);
        return Ok((line(&body), 4));
    }
    if action == "marker_written" {
        body["archive"] = Value::Null;
    }
    attach_guarantee(&mut body, &w.common, run);
    Ok((line(&body), 0))
}

/// §32.x `feat/1b-skill-index`: for the latest worker render of an index
/// node, each skill's SKILL.md read as observed — `full`, `partial`,
/// `read_before_compact` (read, but a compaction came after) or
/// `unobserved` (no host read report; not "unread"). Display only: never a
/// completion proof or a `next()` input (#181). `null` without such a render.
fn skills_read(records: &[af_core::ledger::Record]) -> Value {
    let Some((invocation, attempt, names)) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RenderEmitted(e) if e.role == af_core::record::RenderRole::Worker => Some((
            e.invocation.clone(),
            e.attempt,
            e.skills
                .iter()
                .filter(|s| s.form.as_deref() == Some("index"))
                .map(|s| s.name.clone())
                .collect::<Vec<_>>(),
        )),
        _ => None,
    }) else {
        return Value::Null;
    };
    if names.is_empty() {
        return Value::Null;
    }
    // L-A (#12, 2026-11-08): a compaction after a read can drop what was
    // read from the session's context — only reads after the latest
    // compaction generation count; earlier ones show as `read_before_compact`.
    let compacted = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::SessionGeneration(g)
                if g.cause == af_core::record::GenerationCause::Compact =>
            {
                Some(r.seq)
            }
            _ => None,
        })
        .unwrap_or(0);
    let mut out = Map::new();
    for name in names {
        let all: Vec<(u64, _)> = records
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::SkillRead(x)
                    if x.invocation == invocation
                        && x.attempt == attempt
                        && x.skill == name
                        && x.file == "SKILL.md" =>
                {
                    Some((r.seq, x.coverage))
                }
                _ => None,
            })
            .collect();
        let seen: Vec<_> = all
            .iter()
            .filter(|(seq, _)| *seq > compacted)
            .map(|(_, c)| *c)
            .collect();
        let state = if seen.contains(&af_core::record::ReadCoverage::Full) {
            "full"
        } else if !seen.is_empty() {
            "partial"
        } else if !all.is_empty() {
            "read_before_compact"
        } else {
            "unobserved"
        };
        out.insert(name, json!(state));
    }
    Value::Object(out)
}

pub const PAUSE_USAGE: &str = "usage: af pause [--run <uuidv7>] [--cause user|hold|request]";
pub const RESUME_USAGE: &str = "usage: af resume [--run <uuidv7>]";

#[derive(Debug, Default)]
pub struct PauseOpts {
    pub select: Select,
    pub cause: Option<String>,
}

pub fn parse_pause(args: &[&str]) -> Option<PauseOpts> {
    let mut opts = PauseOpts::default();
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" if opts.select.run.is_none() => {
                let id = *args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                opts.select.run = Some(id.to_owned());
                i += 2;
            }
            "--cause" if opts.cause.is_none() => {
                let cause = *args.get(i + 1)?;
                if !matches!(cause, "user" | "hold" | "request") {
                    return None;
                }
                opts.cause = Some(cause.to_owned());
                i += 2;
            }
            _ => return None,
        }
    }
    Some(opts)
}

#[derive(Debug, Default)]
pub struct ResumeOpts {
    pub select: Select,
}

pub fn parse_resume(args: &[&str]) -> Option<ResumeOpts> {
    let mut opts = ResumeOpts::default();
    let mut i = 0;
    while i < args.len() {
        match args[i] {
            "--run" if opts.select.run.is_none() => {
                let id = *args.get(i + 1)?;
                if !runsel::is_uuidv7(id) {
                    return None;
                }
                opts.select.run = Some(id.to_owned());
                i += 2;
            }
            _ => return None,
        }
    }
    Some(opts)
}

struct PauseCommitCtx<'a> {
    dir: &'a RunDir,
    common: &'a Path,
    run: &'a str,
    dl: Instant,
}

fn read_locked_desired(
    dir: &RunDir,
    common: &Path,
    run: &str,
    lock: &RunLock,
    expected: scope::DesiredState,
    mismatch: (&str, &str),
) -> Result<af_core::Read, (String, u8)> {
    let bytes = dir
        .read_ledger_quiet()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, run);
    if read.error.is_some() {
        return Err((format!("ledger for run {run} is corrupt"), 1));
    }
    let desired = scope::desired_state_checked(dir, &read)
        .map_err(|e| (format!("cannot inspect desired state: {e}"), 1))?;
    if desired == scope::DesiredState::Held {
        return Err((format!("on_hold: run {run} is on hold"), 2));
    }
    if desired != expected {
        scope::check_intent_under_lock(dir, common, run, lock)?;
        return Err((format!("{}: run {run} {}", mismatch.0, mismatch.1), 2));
    }
    Ok(read)
}

fn ensure_repo_not_on_hold(common: &Path) -> Result<(), (String, u8)> {
    match control::check_held(common) {
        Ok(Some(_)) => Err(("on_hold: repository is on hold".to_string(), 2)),
        Ok(None) => Ok(()),
        Err(e) => Err((format!("cannot read control ledger: {e}"), 1)),
    }
}

fn reconcile_recovery_list(common: &Path, run: &str, dl: Instant) -> Vec<&'static str> {
    let mut recovery = recovery_list(common, run, dl);
    recovery.push("reconcile");
    recovery
}

fn arm_pause_resume_guard(
    leader: &Path,
    common: &Path,
    run: &str,
    guard_dl: Instant,
    timer_dl: Instant,
) {
    let _ = crate::reconcile::ensure_run_guard(leader, common, run, guard_dl, true);
    let _ = crate::reconcile::arm_os_timer_with_deadline(leader, common, run, timer_dl, false);
}

fn busy_or_io_error(action: &str, e: io::Error) -> (String, u8) {
    if matches!(
        e.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    ) {
        (format!("busy: {action}: {e}"), 3)
    } else {
        (format!("cannot {action}: {e}"), 1)
    }
}

fn pause_eligibility(
    dir: &RunDir,
    common: &Path,
    run: &str,
    supervised: Option<&scope::SupervisedPause<'_>>,
) -> io::Result<Option<scope::DesiredState>> {
    if let Some(worker) = supervised {
        if !crate::seams::disabled("req_owner_check") && !worker.still_owns_leaf(common, run)? {
            return Ok(None);
        }
        let Some(actual) = scope::read_pause_request(common, run)? else {
            return Ok(None);
        };
        if !worker.request.matches(&actual)? {
            return Ok(None);
        }
    }
    let read = af_core::read(&dir.read_ledger_quiet()?, run);
    match scope::desired_state_checked(dir, &read)? {
        scope::DesiredState::Live => Ok(Some(scope::DesiredState::Live)),
        scope::DesiredState::Aborted => {
            Ok(scope::intent_pending_checked(dir, &read.ledger.records)?
                .then_some(scope::DesiredState::Aborted))
        }
        scope::DesiredState::Unknown => Err(io::Error::other("ledger is corrupt")),
        _ => Ok(None),
    }
}

fn verify_supervised_pause_request(
    common: &Path,
    run: &str,
    worker: &scope::SupervisedPause<'_>,
    request_lock: &scope::PauseRequestLock,
    scope_lookup: &RunScopeLookup,
) -> Result<(), (String, u8)> {
    let actual = request_lock
        .read(run)
        .map_err(|e| (format!("cannot inspect pause.request: {e}"), 1))?
        .ok_or_else(|| {
            (
                "stale_request: pause.request missing under lock".to_owned(),
                1,
            )
        })?;
    let same_request = worker
        .request
        .matches(&actual)
        .map_err(|e| (format!("cannot inspect pause.request identity: {e}"), 1))?;
    if !same_request {
        return Err((
            "stale_request: pause.request changed under lock".to_owned(),
            1,
        ));
    }
    if !crate::seams::disabled("req_owner_check")
        && !worker
            .still_owns_leaf(common, run)
            .map_err(|e| (format!("cannot verify pause.request worker: {e}"), 1))?
    {
        return Err((
            "stale_request: pause.request owner mismatch under lock".to_owned(),
            1,
        ));
    }
    if !crate::seams::disabled("req_owner_check")
        && !matches!(scope_lookup, RunScopeLookup::Active { .. })
    {
        return Err((
            "stale_request: worker scope is no longer active".to_owned(),
            1,
        ));
    }
    Ok(())
}

enum FrozenRunScope<'a> {
    GradeA(&'a af_sandbox::cgroup::Scope),
    GradeC,
}

fn rollback_pause_freeze(
    ctx: &PauseCommitCtx<'_>,
    frozen: Option<FrozenRunScope<'_>>,
    lock: RunLock,
    request_lock: scope::PauseRequestLock,
    failure: (String, u8),
    append_busy: bool,
) -> Outcome {
    let thaw_pending = if let Some(target) = frozen {
        let thaw = match target {
            FrozenRunScope::GradeA(sc) => {
                scope::without_abort_intent(ctx.dir, ctx.dl, || sc.thaw())
            }
            FrozenRunScope::GradeC => scope::without_abort_intent(ctx.dir, ctx.dl, || {
                scope::thaw_grade_c_run(ctx.common, ctx.run, ctx.dl)
            }),
        };
        match thaw {
            Ok(Some(())) => None,
            Ok(None) => {
                let _ = scope::check_intent_under_lock(ctx.dir, ctx.common, ctx.run, &lock);
                return Err((format!("run_not_live: run {} is aborting", ctx.run), 2));
            }
            Err(e) => Some(json!({"what": "thaw", "why": e.to_string()})),
        }
    } else {
        None
    };
    drop(request_lock);
    drop(lock);
    let (pending, recovery) = match thaw_pending {
        Some(pending) => (
            pending,
            recovery_list(ctx.common, ctx.run, ctx.dl)
                .into_iter()
                .filter(|actor| *actor != "supervisor")
                .collect(),
        ),
        None if append_busy => (
            json!({"what": "pause", "why": failure.0}),
            vec!["retry_pause"],
        ),
        None => return Err(failure),
    };
    Ok((
        line(&json!({
            "accepted": false,
            "run": ctx.run,
            "pending": [pending],
            "recovery": recovery,
        })),
        4,
    ))
}

pub fn perform_pause_procedure(
    leader: &Path,
    common: &Path,
    run: &str,
    cause_str: &str,
    supervised: Option<scope::SupervisedPause<'_>>,
    dl: Instant,
) -> Result<(String, u8), (String, u8)> {
    if supervised.is_some() {
        crate::seams::fault("pause.request_observed")?;
    }
    let dir = open_run(common, run)?;
    let initial = pause_eligibility(&dir, common, run, supervised.as_ref())
        .map_err(|e| (format!("cannot inspect pause eligibility: {e}"), 1));
    if supervised.is_none() {
        let exclude = matches!(initial, Ok(Some(scope::DesiredState::Live))).then_some(run);
        let sweep_dl = dl.min(Instant::now() + Duration::from_secs(2));
        crate::reconcile::sweep_repo_until(leader, common, exclude, sweep_dl);
    }
    if initial?.is_none() {
        scope::check_not_held(common, run)?;
        return Err((
            format!("run_not_live: pause no longer applies to run {run}"),
            2,
        ));
    }
    let lock_wait = Duration::from_secs(5);
    let lock = dir
        .lock_timeout_while(
            lock_wait,
            dl.min(Instant::now() + lock_wait * 2),
            RunLockEviction::AfterWait,
            || {
                pause_eligibility(&dir, common, run, supervised.as_ref())
                    .map(|state| state.is_some())
            },
        )
        .map_err(|e| pause_run_lock_error(run, e))?
        .ok_or_else(|| {
            scope::check_not_held(common, run).err().unwrap_or_else(|| {
                (
                    format!("run_not_live: pause no longer applies to run {run}"),
                    2,
                )
            })
        })?;

    scope::check_intent_under_lock(&dir, common, run, &lock)?;
    if let Err((msg, code)) = crate::seams::fault("pause.locked") {
        drop(lock);
        return Err((msg, code));
    }

    let read = read_locked_desired(
        &dir,
        common,
        run,
        &lock,
        scope::DesiredState::Live,
        ("run_not_live", "is not live"),
    )?;

    let scope_lookup = scope::lookup_run_scope(common, run);
    if matches!(scope_lookup, RunScopeLookup::Unscoped)
        && !crate::managed::legacy_pause_safe(&read.ledger.records)
    {
        return Err((
            format!(
                "already_running: cannot confirm managed workers have stopped for unscoped run {run}"
            ),
            2,
        ));
    }

    match scope::without_abort_intent(&dir, dl, || Ok(())) {
        Ok(Some(())) => {}
        Ok(None) => {
            scope::check_intent_under_lock(&dir, common, run, &lock)?;
            return Err((format!("run_not_live: run {run} is aborting"), 2));
        }
        Err(e) if e.kind() == io::ErrorKind::TimedOut => return Err((format!("busy: {e}"), 3)),
        Err(e) => return Err((format!("cannot inspect pause commit gate: {e}"), 1)),
    }

    let request_lock = scope::PauseRequestLock::acquire(common, run, dl)
        .map_err(|e| busy_or_io_error("lock pause.request", e))?;
    if let Some(worker) = &supervised {
        verify_supervised_pause_request(common, run, worker, &request_lock, &scope_lookup)?;
    }

    arm_pause_resume_guard(
        leader,
        common,
        run,
        dl.min(Instant::now() + Duration::from_secs(2)),
        dl,
    );
    scope::check_intent_under_lock(&dir, common, run, &lock)?;

    let ctx = PauseCommitCtx {
        dir: &dir,
        common,
        run,
        dl,
    };
    let frozen_scope = match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            if !crate::seams::disabled("frozen_wait") {
                if let Err(e) = sc.freeze_nowait() {
                    drop(lock);
                    return Err((format!("cannot freeze scope: {e}"), 1));
                }
                let freeze_dl = dl.min(Instant::now() + Duration::from_secs(5));
                if let Some(err) = wait_frozen_outcome_error(run, sc.wait_frozen(freeze_dl)) {
                    return rollback_pause_freeze(
                        &ctx,
                        Some(FrozenRunScope::GradeA(sc)),
                        lock,
                        request_lock,
                        err,
                        false,
                    );
                }
                Some(FrozenRunScope::GradeA(sc))
            } else {
                None
            }
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            if !crate::seams::disabled("frozen_wait") {
                if let Err(e) = scope::freeze_grade_c_run(common, run, dl) {
                    return rollback_pause_freeze(
                        &ctx,
                        Some(FrozenRunScope::GradeC),
                        lock,
                        request_lock,
                        (format!("cannot freeze scope: {e}"), 1),
                        false,
                    );
                }
                Some(FrozenRunScope::GradeC)
            } else {
                None
            }
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => None,
        RunScopeLookup::Error(e) => {
            drop(lock);
            return Err((format!("cannot inspect scope for run {run}: {e}"), 1));
        }
    };

    if let Err((msg, code)) = crate::seams::fault("pause.frozen") {
        return rollback_pause_freeze(&ctx, frozen_scope, lock, request_lock, (msg, code), false);
    }

    let mut paused_rec = start::record(
        "run.paused",
        json!({ "cause": cause_str }),
        start::controller_actor(),
        None,
        None,
    );
    paused_rec.insert("run".into(), json!(run));

    let mut pause_records = vec![paused_rec];
    if !crate::seams::disabled("pause_cancels_tasks") {
        let auth = principal::of_run(&read.ledger.records).authorized_by();
        for (task, attempt) in crate::managed::active_fanout_task_leaves_for_pause(
            &scope_lookup,
            common,
            run,
            &read.ledger.records,
        ) {
            let mut cancel_rec = start::record(
                "attempt.cancelled",
                json!({"task": task, "attempt": attempt, "authorized_by": auth}),
                start::controller_actor(),
                Some(&task),
                Some(attempt),
            );
            cancel_rec.insert("run".into(), json!(run));
            pause_records.push(cancel_rec);
        }
    }

    let tail_hash = read.ledger.tail_hash().to_owned();
    let append_res = if pause_records.len() == 1 {
        dir.append_locked(&lock, pause_records.remove(0), &tail_hash)
            .map(|_| ())
    } else {
        dir.append_batch_locked(&lock, pause_records, &tail_hash)
    };
    match append_res {
        Ok(_) => {}
        Err(AppendError::AbortedIntent) => {
            let _ = scope::check_intent_under_lock(&dir, common, run, &lock);
            return Err(("run_not_live: run has pending abort intent".to_string(), 2));
        }
        Err(AppendError::Conflict) => {
            return rollback_pause_freeze(
                &ctx,
                frozen_scope,
                lock,
                request_lock,
                (
                    "the ledger changed under the run lock; nothing more appended".to_string(),
                    1,
                ),
                false,
            );
        }
        Err(AppendError::Io(e)) => {
            let append_busy = e.kind() == io::ErrorKind::TimedOut;
            let failure = if append_busy {
                (format!("busy: {e}"), 3)
            } else {
                (format!("cannot append run.paused: {e}"), 1)
            };
            return rollback_pause_freeze(
                &ctx,
                frozen_scope,
                lock,
                request_lock,
                failure,
                append_busy,
            );
        }
        Err(AppendError::DurabilityPending(e)) => {
            drop(request_lock);
            drop(lock);
            return Ok((
                line(&json!({
                    "accepted": true,
                    "run": run,
                    "state": "paused",
                    "cause": cause_str,
                    "pending": [{"what": "pause_durability", "why": e.to_string()}],
                    "recovery": reconcile_recovery_list(common, run, dl),
                    "next_command": format!("af reconcile --run {run}"),
                })),
                4,
            ));
        }
    }
    let request_cleanup = if let Some(worker) = supervised {
        request_lock
            .remove_if_matching(run, worker.request)
            .map(|_| ())
    } else {
        request_lock.remove().map(|_| ())
    };

    drop(request_lock);
    drop(lock);

    if let Err((msg, code)) = crate::seams::fault("pause.recorded") {
        return Err((msg, code));
    }

    let mut done = Vec::new();
    let mut pending = Vec::new();
    crate::reconcile::reconcile_one_run(
        leader,
        common,
        run,
        false,
        dl,
        false,
        &mut done,
        &mut pending,
    );

    if let Err(e) = request_cleanup
        && !matches!(scope::read_pause_request(common, run), Ok(None))
        && !pending.iter().any(|item| item["what"] == "pause.request")
    {
        pending.push(json!({"what": "pause.request", "why": e.to_string()}));
    }
    if !pending.is_empty() {
        return Ok((
            line(&json!({
                "run": run,
                "state": "paused",
                "cause": cause_str,
                "pending": pending,
                "recovery": recovery_list(common, run, dl),
            })),
            4,
        ));
    }

    Ok((
        line(&json!({"run": run, "state": "paused", "cause": cause_str})),
        0,
    ))
}

fn wait_frozen_outcome_error(run: &str, result: io::Result<bool>) -> Option<(String, u8)> {
    match result {
        Ok(true) => None,
        Ok(false) => Some((
            format!("busy: timeout waiting for scope freeze confirmation for run {run}"),
            3,
        )),
        Err(e) => Some((format!("cannot confirm scope freeze for run {run}: {e}"), 1)),
    }
}

fn scope_verb_refusal(
    verb: &str,
    cls: ScopeClass,
    detail: Option<String>,
    run: &str,
) -> Option<(String, u8)> {
    match cls {
        ScopeClass::Outside => None,
        ScopeClass::RoleScope => Some((
            format!("forbidden_role: role scope caller cannot {verb} {run}"),
            2,
        )),
        ScopeClass::WorkerLeaf | ScopeClass::ControlOrTaskLeaf | ScopeClass::StartScope => Some((
            format!("forbidden_in_leaf: in-scope caller cannot {verb} {run}"),
            2,
        )),
        ScopeClass::Error => {
            let suffix = detail.map(|d| format!(" ({d})")).unwrap_or_default();
            Some((
                format!("cannot verify execution scope for {verb} on {run}{suffix}"),
                1,
            ))
        }
    }
}

fn pause_run_lock_error(run: &str, error: io::Error) -> (String, u8) {
    if error.kind() == io::ErrorKind::TimedOut {
        (
            format!("busy: timed out waiting for run {run} lock: {error}"),
            3,
        )
    } else {
        (format!("run lock: {error}"), 1)
    }
}

pub fn pause_cmd(opts: &PauseOpts, request_lock: &mut Option<scope::PauseRequestLock>) -> Outcome {
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = resolve(&w, &views, &opts.select, true)?.expect("required");
    refuse_foreign(&w, &views, &run)?;

    let (scope_cls, caller_scope, scope_detail) =
        principal::classify_scope_with_owner(Some(&w.common), Some(&run));
    if scope_cls == ScopeClass::WorkerLeaf {
        if !matches!(caller_scope, CallerScope::Run(ref r) if r == &run) {
            return Err((
                format!("forbidden_in_leaf: worker in another run cannot pause {run}"),
                2,
            ));
        }
        let (leaf, rc) = scope::find_inleaf_worker_identity(&w.common, &run)
            .map_err(|e| (format!("cannot determine in-leaf worker identity: {e}"), 1))?;
        let (lock, durable) =
            scope::publish_pause_request(&w.common, &run, &leaf, rc.supervisor, &rc.boot_id)
                .map_err(|e| busy_or_io_error("publish pause.request", e))?;
        *request_lock = Some(lock);
        let post_publish_error = crate::seams::fault("pause.request_published").err();
        let (why, recovery): (_, &[_]) = if scope::receipt_supervisor_active(&rc) {
            ("awaiting_supervisor", &["supervisor"])
        } else if scope::receipt_supervisor_alive(&rc) {
            ("supervisor_unavailable", &[])
        } else {
            ("supervisor_gone", &["next_af_call"])
        };
        let mut pending = vec![json!({"what": "pause.request", "why": why})];
        if !durable {
            pending.push(json!({"what": "pause.request", "why": "durability_unconfirmed"}));
        }
        if let Some((message, _)) = post_publish_error {
            pending.push(json!({"what": "pause.request", "why": message}));
        }
        return Ok((
            line(&json!({
                "accepted": true,
                "pause_request": true,
                "run": run,
                "leaf": leaf,
                "pending": pending,
                "recovery": recovery,
            })),
            4,
        ));
    }
    if let Some(err) = scope_verb_refusal("pause", scope_cls, scope_detail, &run) {
        return Err(err);
    }
    if principal::derive_scoped(Some(&w.common), Some(&run)) != Principal::Human {
        return Err((
            "needs_human: pause requires a human principal (CONTRACTS.md §5.3)".to_owned(),
            2,
        ));
    }

    let cause = opts.cause.as_deref().unwrap_or("user");
    let dl = Instant::now() + Duration::from_secs(20);
    perform_pause_procedure(&w.leader, &w.common, &run, cause, None, dl)
}

fn resume_scope_pending(
    common: &Path,
    rid: &str,
) -> Result<Option<(&'static str, &'static str)>, (String, u8)> {
    match scope::lookup_run_scope(common, rid) {
        RunScopeLookup::ActiveGradeC { .. } => {
            let dl = Instant::now() + Duration::from_secs(2);
            if scope::is_grade_c_run_frozen(common, rid, dl) {
                Ok(Some(("thaw", "scope_frozen")))
            } else {
                match scope::list_grade_c_receipts_checked(common, rid) {
                    Ok(receipts) if !receipts.is_empty() => {
                        Ok(Some(("kill_scope", "members_remain")))
                    }
                    Ok(_) => Ok(None),
                    Err(e) => Err((format!("cannot inspect Grade C receipts: {e}"), 1)),
                }
            }
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => Ok(None),
        RunScopeLookup::Error(e) => Err((format!("scope lookup error: {e}"), 1)),
        RunScopeLookup::Active { scope: sc, .. } => match sc.populated() {
            Ok(true) => Ok(Some(("kill_scope", "members_remain"))),
            Ok(false) => match sc.frozen() {
                Ok(true) => Ok(Some(("thaw", "scope_frozen"))),
                Ok(false) => Ok(None),
                Err(e) => Err((format!("cannot inspect scope freeze state: {e}"), 1)),
            },
            Err(e) => Err((format!("cannot inspect scope populated state: {e}"), 1)),
        },
    }
}

fn lock_paused_run_for_resume(
    dir: &RunDir,
    common: &Path,
    run: &str,
    dl: Instant,
) -> Result<(RunLock, af_core::Read), (String, u8)> {
    let lock = dir
        .lock_timeout_or_kill_holder(Duration::from_secs(60), dl)
        .map_err(|e| pause_run_lock_error(run, e))?;
    scope::check_intent_under_lock(dir, common, run, &lock)?;
    let read = read_locked_desired(
        dir,
        common,
        run,
        &lock,
        scope::DesiredState::Paused,
        ("conflict_state", "is not paused"),
    )?;
    ensure_repo_not_on_hold(common)?;
    Ok((lock, read))
}

struct ResumeBatch {
    records: Vec<serde_json::Map<String, Value>>,
    next_attempt: u64,
}

fn build_resume_records(
    common: &Path,
    run: &str,
    records: &[Record],
) -> Result<ResumeBatch, (String, u8)> {
    let task = scope::session_task(records)
        .ok_or_else(|| (format!("run {run} has no session task"), 1))?;
    let last_attempt = scope::latest_attempt_for_task(records, &task).unwrap_or(0);
    let next_attempt = last_attempt
        .checked_add(1)
        .ok_or_else(|| (format!("attempt number overflow for task {task}"), 1))?;
    let principal = principal::of_run_scoped(Some(common), Some(run), records);
    let nonce = start::nonce().map_err(|e| (format!("random: {e}"), 1))?;

    let mut resumed_rec = start::record(
        "run.resumed",
        json!({}),
        start::controller_actor(),
        None,
        None,
    );
    resumed_rec.insert("run".into(), json!(run));

    let mut reserved_payload = json!({
        "task": task,
        "attempt": next_attempt,
        "nonce": nonce,
        "cause": "resume",
        "principal": principal.kind(),
        "recorded_by": principal::recorded_by_agent(),
    });
    if last_attempt > 0
        && crate::managed::can_supersede_session_attempt(records, &task, last_attempt)
    {
        reserved_payload["supersedes_attempt"] = json!(last_attempt);
    }
    let mut reserved_rec = start::record(
        "attempt.reserved",
        reserved_payload,
        start::controller_actor(),
        Some(&task),
        Some(next_attempt),
    );
    reserved_rec.insert("run".into(), json!(run));

    let mut resume_records = vec![resumed_rec];
    let mut fanout_resumes: std::collections::BTreeMap<&str, u64> =
        std::collections::BTreeMap::new();
    for (branch, previous) in crate::managed::unstarted_fanout_allocations(records) {
        fanout_resumes.insert(branch, previous);
    }
    for (branch, previous) in crate::managed::pause_cancelled_fanout_allocations(records) {
        fanout_resumes.insert(branch, previous);
    }
    for (branch, previous) in fanout_resumes {
        if branch == task {
            continue;
        }
        let attempt = previous
            .checked_add(1)
            .ok_or_else(|| (format!("attempt number overflow for task {branch}"), 1))?;
        let nonce = start::nonce().map_err(|e| (format!("random: {e}"), 1))?;
        let mut record = start::record(
            "attempt.reserved",
            json!({
                "task": branch, "attempt": attempt, "nonce": nonce, "cause": "resume",
                "supersedes_attempt": previous, "principal": principal.kind(),
                "recorded_by": principal::recorded_by_agent(),
            }),
            start::controller_actor(),
            Some(branch),
            Some(attempt),
        );
        record.insert("run".into(), json!(run));
        resume_records.push(record);
    }
    resume_records.push(reserved_rec);
    Ok(ResumeBatch {
        records: resume_records,
        next_attempt,
    })
}

pub fn resume_cmd(opts: &ResumeOpts) -> Outcome {
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    let run = resolve(&w, &views, &opts.select, true)?.expect("required");
    refuse_foreign(&w, &views, &run)?;

    let (scope_cls, scope_detail) = principal::classify_scope_detail(Some(&w.common), Some(&run));
    if let Some(err) = scope_verb_refusal("resume", scope_cls, scope_detail, &run) {
        return Err(err);
    }
    if principal::derive_scoped(Some(&w.common), Some(&run)) != Principal::Human {
        return Err((
            "needs_human: resume requires a human principal (CONTRACTS.md §5.3)".to_owned(),
            2,
        ));
    }

    crate::reconcile::sweep_current_repo();

    let dir = open_run(&w.common, &run)?;
    let lock_dl = Instant::now() + Duration::from_secs(60);
    let (lock, read) = lock_paused_run_for_resume(&dir, &w.common, &run, lock_dl)?;

    let (final_lock, read_for_attempt) = if resume_scope_pending(&w.common, &run)?.is_some() {
        drop(lock);
        let mut done = Vec::new();
        let mut pending = Vec::new();
        let rec_dl = Instant::now() + Duration::from_secs(10);
        crate::reconcile::reconcile_one_run(
            &w.leader,
            &w.common,
            &run,
            false,
            rec_dl,
            false,
            &mut done,
            &mut pending,
        );

        crate::seams::fault("resume.reconciled")?;
        let (lock2, read2) = lock_paused_run_for_resume(
            &dir,
            &w.common,
            &run,
            Instant::now() + Duration::from_secs(60),
        )?;
        if let Some((what, why)) = resume_scope_pending(&w.common, &run)? {
            let pending = json!({"what": what, "why": why});
            drop(lock2);
            return Ok((
                line(&json!({
                    "accepted": true,
                    "run": run,
                    "state": "paused",
                    "pending": [pending],
                    "recovery": recovery_list(&w.common, &run, Instant::now() + Duration::from_millis(250)),
                })),
                4,
            ));
        }
        (lock2, read2)
    } else {
        (lock, read)
    };

    let records = &read_for_attempt.ledger.records;
    if crate::managed::enabled(records)
        && !crate::managed::parallel(records)
        && !crate::managed::serial_resume_safe(records)
    {
        return Err((
            format!("unknown_unresolved: managed stop authority for run {run} is unproven"),
            2,
        ));
    }

    scope::remove_pause_request(&w.common, &run, lock_dl)
        .map_err(|e| busy_or_io_error("remove pause.request", e))?;

    let ResumeBatch {
        records: resume_records,
        next_attempt,
    } = build_resume_records(&w.common, &run, records)?;
    let tail_hash = read_for_attempt.ledger.tail_hash().to_owned();
    crate::seams::fault("resume.before_append")?;
    match dir.append_batch_locked(&final_lock, resume_records, &tail_hash) {
        Ok(_) => {}
        Err(AppendError::AbortedIntent) => {
            let _ = scope::check_intent_under_lock(&dir, &w.common, &run, &final_lock);
            return Err(("run_not_live: run has pending abort intent".to_string(), 2));
        }
        Err(AppendError::Conflict) => {
            drop(final_lock);
            return Err((
                "the ledger changed under the run lock; nothing more appended".to_string(),
                1,
            ));
        }
        Err(AppendError::DurabilityPending(e)) => {
            drop(final_lock);
            let guard_dl = Instant::now() + Duration::from_secs(2);
            arm_pause_resume_guard(&w.leader, &w.common, &run, guard_dl, guard_dl);
            return Ok((
                line(&json!({
                    "accepted": true,
                    "run": run,
                    "state": "live",
                    "attempt": next_attempt,
                    "pending": [{"what": "resume_durability", "why": e.to_string()}],
                    "recovery": reconcile_recovery_list(&w.common, &run, guard_dl),
                    "next_command": format!("af reconcile --run {run}"),
                })),
                4,
            ));
        }
        Err(AppendError::Io(e)) => {
            drop(final_lock);
            return Err(busy_or_io_error("append resume records", e));
        }
    }

    drop(final_lock);
    Ok((
        line(&json!({"run": run, "resumed": true, "attempt": next_attempt})),
        0,
    ))
}

#[cfg(test)]
mod tests {
    use super::merge_more;
    use crate::interp::Driven;
    use af_core::Blocked;
    use serde_json::json;

    mod legacy_checkout {
        use super::super::*;
        use af_core::ledger::{self, Ledger};
        use std::{fs, process::Command};

        const RUN: &str = "0192f3a4-5b6c-7000-8000-000000000098";

        struct Checkout {
            root: PathBuf,
            leader: PathBuf,
            common: PathBuf,
            name: String,
            path: PathBuf,
            base: String,
            bytes: Vec<u8>,
        }

        impl Checkout {
            fn new(case: &str) -> Self {
                let root = fs::canonicalize(std::env::temp_dir())
                    .unwrap()
                    .join(format!("af-legacy-checkout-{case}-{}", std::process::id()));
                fs::create_dir(&root).unwrap();
                let leader = root.join("leader");
                fs::create_dir(&leader).unwrap();
                let name = format!("int-{RUN}");
                let mut checkout = Self {
                    common: leader.join(".git"),
                    path: root.join(&name),
                    root,
                    leader,
                    name,
                    base: String::new(),
                    bytes: Vec::new(),
                };
                checkout.git(&checkout.leader, &["init", "-q", "-b", "main"]);
                checkout.git(
                    &checkout.leader,
                    &["commit", "-q", "--allow-empty", "-m", "init"],
                );
                checkout.base = checkout.git(&checkout.leader, &["rev-parse", "HEAD"]);
                checkout.git(
                    &checkout.leader,
                    &[
                        "worktree",
                        "add",
                        "-q",
                        "-b",
                        &checkout.name,
                        checkout.path.to_str().unwrap(),
                    ],
                );
                fs::create_dir_all(checkout.common.join("agent-flow/runs").join(RUN)).unwrap();
                let mut genesis = rec(
                    "run.created",
                    json!({
                        "kit_version": VERSION, "render_format": "1", "pricing_digest": "d",
                        "prompt_protocol_digest": "d", "providers": [],
                        "host_compat": {"host": "generic", "registered": false, "roles": []},
                        "enforcement": "none", "integration_base_oid": checkout.base,
                        "cost": {"coverage": "controller_spawned_only"}, "principal": "harness",
                    }),
                    None,
                    None,
                );
                genesis.insert("run".into(), json!(RUN));
                checkout.bytes = ledger::seal_genesis(RUN, genesis).unwrap();
                let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
                for (kind, payload) in [
                    (
                        "policy.pinned",
                        json!({
                            "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                            "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                            "max_node_invocations": null,
                            "provider_retry": {"max": 3, "backoff_s": [1]},
                            "verify": {"rerun_on_fail": 1}, "changed_paths_max": 10,
                        }),
                    ),
                    (
                        "bundle.pinned",
                        json!({
                            "graph": {
                                "id": "core-stage1", "version": 1, "digest_source": "d",
                                "digest_expanded": digest, "treatment_digest": "d", "subgraphs": {},
                                "node_types": {}, "prompts": {}, "loader_format": "1",
                                "source": null, "eval_status": "candidate", "selected_by": "explicit",
                            },
                            "team": null, "skills": {}, "skills_placements": {},
                            "profile": {
                                "stacks": [], "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                                "detect_rules_digest": "d", "stacks_declaration_digest": "d",
                                "effective_digest": "d",
                            },
                        }),
                    ),
                    (
                        "ws.allocated",
                        json!({
                            "ws": checkout.name, "kind": "integration", "path": checkout.path,
                            "branch": format!("refs/heads/{}", checkout.name), "base_oid": checkout.base,
                            "host_registrations": null,
                        }),
                    ),
                    (
                        "decision.opened",
                        json!({
                            "id": "d1", "question": "Free text?", "options": [],
                            "blocking": true, "handoff_seq": 1,
                        }),
                    ),
                ] {
                    checkout.append(rec(kind, payload, None, None));
                }
                checkout
            }

            fn git(&self, cwd: &Path, args: &[&str]) -> String {
                let out = Command::new("git")
                    .args(["-c", "user.name=t", "-c", "user.email=t@e"])
                    .args(args)
                    .current_dir(cwd)
                    .env("GIT_CONFIG_NOSYSTEM", "1")
                    .env("GIT_CONFIG_GLOBAL", "/dev/null")
                    .env_remove("GIT_DIR")
                    .env_remove("GIT_WORK_TREE")
                    .output()
                    .unwrap();
                assert!(
                    out.status.success(),
                    "git {args:?}: {}",
                    String::from_utf8_lossy(&out.stderr)
                );
                String::from_utf8(out.stdout).unwrap().trim().to_owned()
            }

            fn append(&mut self, mut record: Map<String, Value>) {
                record.insert("run".into(), json!(RUN));
                self.bytes
                    .extend(ledger::seal_next(&self.bytes, RUN, record).unwrap());
            }

            fn ledger(&self) -> Ledger {
                let read = ledger::read(&self.bytes, RUN);
                assert_eq!(read.error, None);
                read.ledger
            }

            fn registration(&self) -> Registration {
                af_boundary::repo::registration(&self.common, &self.path).unwrap()
            }

            fn observe(&self, records: &[Record]) -> Result<WorktreeObservation, (String, u8)> {
                observe_continue_worktree(&self.common, &self.leader, RUN, &self.path, records)
            }

            fn preflight(&self, args: &[&str], records: &[Record]) -> Result<bool, (String, u8)> {
                let opts = parse_continue(args).unwrap();
                let w = Where {
                    location: af_git::locate(&self.leader).unwrap(),
                    common: self.common.clone(),
                    leader: self.leader.clone(),
                };
                let (name, path, live, _) = runsel::integration_ws(records).unwrap();
                assert!(live);
                let views = [RunView {
                    run: RUN.to_owned(),
                    claim: claim::exists(&self.leader, RUN),
                    records: Some(records.to_vec()),
                    active: true,
                    ws: Some((name, path.clone())),
                    ws_live: live,
                }];
                let run = resolve(&w, &views, &opts.select, true)?.unwrap();
                continue_preflight(
                    &w,
                    &opts,
                    &run,
                    records,
                    Some(&path),
                    latest_attempt(records).as_ref(),
                )
            }

            fn board_row(&self, records: &[Record]) -> Value {
                let board = crate::board::project_board(
                    &self.leader,
                    &self.common,
                    Some(RUN),
                    &[RUN.to_owned()],
                    &crate::control::ControlState::default(),
                    |_| (crate::board::GenesisProbe::Present, Some(records)),
                );
                let rows = board["runs"].as_array().unwrap();
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0]["run"], RUN);
                assert_eq!(rows[0]["desired"], "live");
                rows[0].clone()
            }

            fn assert_board_unavailable(&self, records: &[Record]) {
                let row = self.board_row(records);
                assert_eq!(row["worktree"], Value::Null);
                assert_eq!(row["actions"], json!([]));
                assert_eq!(row["next_command"], Value::Null);
                self.assert_no_claim_or_ledger();
            }

            fn assert_no_claim_or_ledger(&self) {
                assert!(!claim::exists(&self.leader, RUN));
                assert!(
                    !self
                        .common
                        .join("agent-flow/runs")
                        .join(RUN)
                        .join("ledger.jsonl")
                        .exists()
                );
            }
        }

        impl Drop for Checkout {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.root);
            }
        }

        fn assert_refused<T>(result: Result<T, (String, u8)>, reason: &str) {
            match result {
                Err((message, code)) => {
                    assert_eq!(code, 2);
                    assert_eq!(message.split_once(':').unwrap().0, reason);
                }
                Ok(_) => panic!("expected {reason}"),
            }
        }

        #[test]
        fn registration_without_birth_time_requires_a_backed_claim() {
            let reg = Registration {
                entry: "int-workspace".to_owned(),
                dev: 11,
                ino: 22,
                btime_ns: None,
            };
            let mut allocation: af_core::record::WsAllocated = serde_json::from_value(json!({
                "ws": "int-workspace", "kind": "integration", "path": "/original",
                "branch": "refs/heads/int-workspace", "base_oid": "a",
                "identity": {"entry": reg.entry, "dev": reg.dev, "ino": reg.ino}
            }))
            .unwrap();
            let proof = serde_json::from_slice::<Value>(&claim::body(
                RUN,
                &allocation.ws,
                Path::new(&allocation.path),
                &reg,
                4,
            ))
            .unwrap();
            let mut wrong_allocation = proof.clone();
            wrong_allocation["ws_allocated_seq"] = json!(5);
            let mut wrong_inode = proof.clone();
            wrong_inode["checkout_identity"]["ino"] = json!(33);
            for claim in [
                None,
                Some(json!({})),
                Some(wrong_allocation),
                Some(wrong_inode),
            ] {
                assert!(matches!(
                    observe_registered_worktree(RUN, 4, &allocation, reg.clone(), || claim),
                    Err(WorktreeObservationError::HistoricalProofMissing)
                ));
            }
            assert!(matches!(
                observe_registered_worktree(RUN, 4, &allocation, reg.clone(), || Some(proof.clone())),
                Ok(WorktreeObservation::LegacyClaim(registered)) if registered == reg
            ));
            allocation.identity.as_mut().unwrap().btime_ns = Some(1);
            assert!(matches!(
                observe_registered_worktree(RUN, 4, &allocation, reg.clone(), || None),
                Err(WorktreeObservationError::HistoricalProofMissing)
            ));
            assert!(matches!(
                observe_registered_worktree(RUN, 4, &allocation, reg.clone(), || Some(proof)),
                Ok(WorktreeObservation::LegacyClaim(registered)) if registered == reg
            ));
            let replacement = Registration {
                btime_ns: Some(2),
                ..reg.clone()
            };
            let observed = observe_registered_worktree(RUN, 4, &allocation, replacement, || {
                panic!("a measured replacement does not need a claim lookup")
            })
            .ok()
            .unwrap();
            assert_eq!(
                observed.state_and_record_change(&[], &allocation.ws).0,
                WsState::Replaced
            );
            let original = Registration {
                btime_ns: Some(1),
                ..reg
            };
            assert!(matches!(
                observe_registered_worktree(RUN, 4, &allocation, original, || None),
                Ok(WorktreeObservation::Exact(_))
            ));
        }

        #[test]
        fn absent_checkout_records_claim_missing_once() {
            let mut checkout = Checkout::new("absent");
            checkout.registration();
            checkout.git(
                &checkout.leader,
                &["worktree", "remove", checkout.path.to_str().unwrap()],
            );
            assert!(!checkout.path.exists());

            let before = checkout.ledger();
            checkout.assert_board_unavailable(&before.records);
            assert!(
                !checkout
                    .preflight(&["--run", RUN], &before.records)
                    .unwrap()
            );
            let observation = checkout.observe(&before.records).unwrap();
            let (state, change) =
                observation.state_and_record_change(&before.records, &checkout.name);
            assert_eq!(state, WsState::Absent);
            checkout.append(change.expect("continue must record the loss"));
            let (_, _, _, seq) = runsel::integration_ws(&before.records).unwrap();
            assert!(
                !observation
                    .recreate_claim(
                        &checkout.common,
                        &checkout.leader,
                        RUN,
                        &checkout.name,
                        &checkout.path,
                        seq
                    )
                    .unwrap()
            );
            let after = checkout.ledger();
            let [added] = &after.records[before.records.len()..] else {
                panic!("expected one observation");
            };
            assert_eq!(
                added.payload,
                Payload::WsObserved(af_core::record::WsObserved {
                    ws: checkout.name.clone(),
                    state: WsState::Absent,
                    identity: String::new(),
                }),
            );
            let decision = af_core::next::fold(&after.records).decide();
            assert_eq!(decision, Decision::Blocked(Blocked::ClaimMissing));
            assert_eq!(crate::exit_code(&decision), 2);
            let observation = checkout.observe(&after.records).unwrap();
            assert_eq!(
                observation.state_and_record_change(&after.records, &checkout.name),
                (WsState::Absent, None),
            );
            checkout.assert_no_claim_or_ledger();
        }

        #[test]
        fn invalid_git_pointer_is_unverified() {
            let checkout = Checkout::new("invalid");
            checkout.registration();
            let pointer = checkout.path.join(".git");
            fs::rename(&pointer, checkout.root.join("saved-pointer")).unwrap();
            fs::write(pointer, "invalid Git pointer\n").unwrap();

            let ledger = checkout.ledger();
            checkout.assert_board_unavailable(&ledger.records);
            assert_refused(
                checkout.preflight(&["--run", RUN], &ledger.records),
                "worktree_registration_unverified",
            );
            assert!(checkout.path.is_dir());
            checkout.assert_no_claim_or_ledger();
            assert_eq!(checkout.ledger(), ledger);
        }

        #[test]
        fn later_observation_cannot_prove_a_legacy_checkout_but_the_original_claim_can() {
            let mut checkout = Checkout::new("legacy");
            let original = checkout.registration();
            let ledger = checkout.ledger();
            let (_, _, _, seq) = runsel::integration_ws(&ledger.records).unwrap();
            let proof = claim::body(RUN, &checkout.name, &checkout.path, &original, seq);
            claim::publish(&checkout.leader, RUN, &proof).unwrap();
            let proven_row = checkout.board_row(&ledger.records);
            assert_eq!(proven_row["worktree"], json!(checkout.path));
            assert_eq!(proven_row["actions"][0]["op"], "decide");
            assert!(proven_row["next_command"].is_array());
            assert!(claim::release(&checkout.leader, RUN).unwrap());

            checkout.assert_board_unavailable(&ledger.records);
            assert_refused(
                checkout.preflight(&["--run", RUN], &ledger.records),
                "worktree_identity_unproven",
            );
            assert_eq!(checkout.registration(), original);
            checkout.assert_no_claim_or_ledger();
            assert_eq!(checkout.ledger(), ledger);

            let parked = checkout.root.join("parked");
            let parked_path = parked.to_str().unwrap();
            let path = checkout.path.to_str().unwrap().to_owned();
            checkout.git(&checkout.leader, &["worktree", "move", &path, parked_path]);
            checkout.git(&parked, &["switch", "--detach", &checkout.base]);
            checkout.git(
                &checkout.leader,
                &["worktree", "add", "-q", &path, &checkout.name],
            );
            let replacement = checkout.registration();
            assert_ne!(replacement.ino, original.ino);
            assert_eq!(
                checkout.git(&checkout.path, &["symbolic-ref", "HEAD"]),
                format!("refs/heads/{}", checkout.name)
            );
            assert_eq!(
                checkout.git(&checkout.path, &["rev-parse", "HEAD"]),
                checkout.base
            );
            checkout.append(rec("ws.observed", json!({
                "ws": checkout.name,
                "state": WsState::Present,
                "identity": format!("{}:{}:{}", replacement.entry, replacement.dev, replacement.ino),
            }), None, None));
            let later = checkout.ledger();
            checkout.assert_board_unavailable(&later.records);
            assert_refused(
                checkout.preflight(&["--run", RUN], &later.records),
                "worktree_identity_unproven",
            );
            assert_refused(
                checkout.preflight(
                    &["--worktree", &checkout.name, "--take-over"],
                    &later.records,
                ),
                "worktree_identity_unproven",
            );
            assert_eq!(checkout.registration(), replacement);
            checkout.assert_no_claim_or_ledger();
            assert_eq!(checkout.ledger(), later);

            checkout.git(&checkout.leader, &["worktree", "remove", &path]);
            checkout.git(&checkout.leader, &["worktree", "move", parked_path, &path]);
            checkout.git(&checkout.path, &["switch", &checkout.name]);
            assert_eq!(checkout.registration(), original);
            claim::publish(&checkout.leader, RUN, &proof).unwrap();
            for records in [&ledger.records, &later.records] {
                assert!(!checkout.preflight(&["--run", RUN], records).unwrap());
                let observed = checkout.observe(records).unwrap();
                assert!(
                    matches!(&observed, WorktreeObservation::LegacyClaim(reg) if *reg == original)
                );
                assert_eq!(
                    observed.state_and_record_change(records, &checkout.name),
                    (WsState::Present, None),
                );
                assert!(
                    !observed
                        .recreate_claim(
                            &checkout.common,
                            &checkout.leader,
                            RUN,
                            &checkout.name,
                            &checkout.path,
                            seq
                        )
                        .unwrap()
                );
                assert_eq!(crate::exit_code(&af_core::next::fold(records).decide()), 0);
            }
            assert_eq!(fs::read(claim::path(&checkout.leader, RUN)).unwrap(), proof);
            assert_eq!(checkout.ledger(), later);
            let restored_row = checkout.board_row(&later.records);
            for key in ["worktree", "actions", "next_command"] {
                assert_eq!(restored_row[key], proven_row[key]);
            }
        }
    }

    #[test]
    fn continue_report_preserves_its_collected_rows_and_status_lines() {
        let collected = json!({"task": "t1", "attempt": 1, "result": "closed"});
        let outcome = ("{\"appended\":[6]}\nstatus_json: {}\n".to_owned(), 2);
        let (text, code) =
            super::with_continue_results(outcome, Some(vec![3, 6]), vec![collected.clone()]);
        let (report, status) = text.split_once('\n').unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(report).unwrap(),
            json!({"appended": [3, 6], "collected": [collected]})
        );
        assert_eq!(status, "status_json: {}\n");
        assert_eq!(code, 2);
    }

    #[test]
    fn delegated_interrupt_preserves_collected_rows_and_appends() {
        let collected = json!({"task": "t1", "attempt": 1, "result": "closed"});
        let mut parent = super::ContinueResult {
            outcome: Ok((String::new(), 0)),
            appended: vec![3],
            collected: vec![collected.clone()],
        };
        let child = super::ContinueResult {
            outcome: Err(("interrupted; delegated continue stopped".into(), 130)),
            appended: vec![6, 7],
            collected: Vec::new(),
        };
        super::merge_delegated_continue(&mut parent, Ok(child));
        assert_eq!(
            parent.outcome,
            Err(("interrupted; delegated continue stopped".into(), 130))
        );
        let line = super::interrupted_or_partial_report(
            &parent.collected,
            Some(parent.appended.as_slice()),
        )
        .expect("partial report line");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(line.trim()).unwrap(),
            json!({"collected": [collected], "appended": [3, 6, 7]})
        );
    }

    #[test]
    fn controller_jobs_are_only_eligible_for_a_readable_live_run() {
        use super::*;

        let run = "0192f3a4-5b6c-7000-8000-000000000078";
        let mut genesis = rec(
            "run.created",
            json!({
                "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                "prompt_protocol_digest": "q", "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none", "integration_base_oid": "aaaa",
                "cost": {"coverage": "controller_spawned_only"}
            }),
            None,
            None,
        );
        genesis.insert("run".into(), json!(run));
        let opts = ContinueOpts::default();
        let live = af_core::ledger::seal_genesis(run, genesis).unwrap();
        assert!(continue_may_run_controller_jobs(
            &opts,
            &af_core::read(&live, run)
        ));
        assert!(!continue_may_run_controller_jobs(
            &opts,
            &af_core::read(b"corrupt\n", run)
        ));
        for (kind, payload) in [
            ("run.done", json!({"sha": "aaaa"})),
            (
                "run.aborted",
                json!({
                    "authorized_by": Principal::Human.authorized_by(),
                    "recorded_by": principal::recorded_by_agent(),
                }),
            ),
        ] {
            let mut terminal = rec(kind, payload, None, None);
            terminal.insert("run".into(), json!(run));
            let mut bytes = live.clone();
            bytes.extend(af_core::ledger::seal_next(&live, run, terminal).unwrap());
            let read = af_core::read(&bytes, run);
            assert!(read.error.is_none());
            assert!(runsel::ended(&read.ledger.records));
            assert!(!continue_may_run_controller_jobs(&opts, &read));
        }
    }

    #[test]
    fn merge_more_replaces_render_and_render_blocked_and_adds_edges() {
        let mut driven = Driven {
            render: Some(json!({"old": true})),
            render_blocked: None,
            edges: 1,
            leader_ff: Some("kept".into()),
        };
        let more = Driven {
            render: None,
            render_blocked: Some(Blocked::BundleInvalid),
            edges: 2,
            leader_ff: Some("ignored".into()),
        };
        merge_more(&mut driven, more);
        assert_eq!(driven.edges, 3);
        assert!(
            driven.render.is_none(),
            "the later pass replaces the render pair"
        );
        assert_eq!(driven.render_blocked, Some(Blocked::BundleInvalid));
        assert_eq!(driven.leader_ff.as_deref(), Some("kept"));

        let more = Driven {
            render: Some(json!({"new": true})),
            ..Driven::default()
        };
        merge_more(&mut driven, more);
        assert_eq!(driven.render, Some(json!({"new": true})));
        assert!(driven.render_blocked.is_none());
    }

    #[test]
    fn merge_more_keeps_the_earlier_render_when_the_later_pass_has_none() {
        let mut driven = Driven {
            render: Some(json!({"old": true})),
            edges: 1,
            ..Driven::default()
        };
        merge_more(
            &mut driven,
            Driven {
                edges: 1,
                ..Driven::default()
            },
        );
        assert_eq!(driven.edges, 2);
        assert_eq!(driven.render, Some(json!({"old": true})));
    }

    #[test]
    fn writer_done_durability_pending_and_reload_failure_keep_leader_ff_pending_then_recover() {
        use super::*;
        use crate::interp::Ledger;
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-writer-dp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let run = "0192f3a4-5b6c-7000-8000-000000000077";
        let run_dir = root.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();

        let genesis_map = rec(
            "run.created",
            json!({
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
            None,
            None,
        );
        let mut g_with_run = genesis_map;
        g_with_run.insert("run".into(), json!(run));
        let line = af_core::ledger::seal_genesis(run, g_with_run).unwrap();
        std::fs::write(run_dir.join("ledger.jsonl"), &line).unwrap();
        std::fs::write(
            run_dir.join("leader_ff.pending"),
            b"{\"schema\":1,\"branch\":\"refs/heads/main\",\"base\":\"aaaa\",\"sha\":\"bbbb\"}\n",
        )
        .unwrap();

        let dir = RunDir::open(&root, run).unwrap();
        let mut wr = Writer {
            dir: &dir,
            lock: None,
            commit_gate: None,
            run: run.to_owned(),
            records: Vec::new(),
            appended: Vec::new(),
            post_rename_pending: false,
        };
        wr.lock = Some(dir.lock().unwrap());
        wr.reload().unwrap();

        // Inject dir fsync failure AFTER renameat on `run.done` AND chmod ledger 0000 so `reload()` also fails.
        RunDir::inject_next_replace_dir_sync_failure();
        let done_rec = rec("run.done", json!({"sha": "bbbb"}), None, None);
        let push_err = wr.push(done_rec).unwrap_err();
        assert!(
            push_err.0.contains("cannot sync ledger directory"),
            "{push_err:?}"
        );
        assert!(wr.post_rename_pending);
        std::fs::set_permissions(
            run_dir.join("ledger.jsonl"),
            std::fs::Permissions::from_mode(0o000),
        )
        .unwrap();
        // Both post_rename_pending AND fail-closed reload error MUST report `run.done` committed -> NO rollback!
        assert!(wr.run_done_committed());
        wr.post_rename_pending = false;
        assert!(wr.run_done_committed());
        assert!(crate::leader_ff::has_pending_in_run_dir(&run_dir).unwrap());
        wr.release();

        // Next acquisition restores permissions, sees `run.done` in ledger, fsyncs dir and clears `leader_ff.pending`.
        std::fs::set_permissions(
            run_dir.join("ledger.jsonl"),
            std::fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let lock2 = dir.lock().unwrap();
        dir.confirm_durable(&lock2).unwrap();
        let read2 = read_records(&dir).unwrap();
        let has_done2 = read2
            .ledger
            .records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)));
        assert!(has_done2);
        crate::leader_ff::reconcile_pending_for_run(&root, run, has_done2).unwrap();
        assert!(!crate::leader_ff::has_pending_in_run_dir(&run_dir).unwrap());
        drop(lock2);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn continue_run_refuses_on_hold_and_corrupt_control_ledger() {
        use super::*;

        let root = std::env::temp_dir().join(format!("af-continue-hold-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let common = root.join(".git");
        let run = "0192f3a4-5b6c-7000-8000-000000000088";
        let run_dir = common.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();

        let mut genesis = rec(
            "run.created",
            json!({
                "kit_version": VERSION,
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"},
            }),
            None,
            None,
        );
        genesis.insert("run".into(), json!(run));
        let line = af_core::ledger::seal_genesis(run, genesis).unwrap();
        std::fs::write(run_dir.join("ledger.jsonl"), &line).unwrap();

        let ctl_lock = crate::control::TimedLock::acquire(
            &crate::control::control_lock_path(&common),
            "hold-test",
            std::time::Duration::from_secs(1),
            crate::control::HolderKillPolicy::Never,
        )
        .unwrap();
        crate::control::append_under_lock(
            &common,
            &ctl_lock,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        drop(ctl_lock);

        let w = Where {
            location: af_git::Location {
                top: root.clone(),
                linked: false,
                common: common.clone(),
            },
            leader: root.clone(),
            common: common.clone(),
        };
        let opts = ContinueOpts {
            select: Select {
                run: Some(run.to_owned()),
                worktree: None,
            },
            ..Default::default()
        };
        let mut progress = ContinueProgress::default();
        let appends = Arc::new(Mutex::new(Vec::new()));
        let (msg, code) = continue_run_in(&w, &opts, None, &mut progress, &appends).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("on_hold"), "{msg}");
        assert!(progress.collected.is_empty());

        let dir = RunDir::open(&common, run).unwrap();
        assert_eq!(read_records(&dir).unwrap().ledger.records.len(), 1);

        let mut wr = Writer {
            dir: &dir,
            lock: None,
            commit_gate: None,
            run: run.to_owned(),
            records: Vec::new(),
            appended: Vec::new(),
            post_rename_pending: false,
        };
        let (wmsg, wcode) = wr.acquire().unwrap_err();
        assert_eq!(wcode, 2, "{wmsg}");
        assert!(wmsg.contains("on_hold"), "{wmsg}");
        wr.release();

        std::fs::write(common.join("agent-flow/control.jsonl"), b"{corrupt\n").unwrap();
        let (cmsg, ccode) = continue_run_in(&w, &opts, None, &mut progress, &appends).unwrap_err();
        assert_eq!(ccode, 1, "{cmsg}");
        assert_eq!(read_records(&dir).unwrap().ledger.records.len(), 1);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn wait_frozen_and_scope_refusal_match_contract_exit_codes() {
        use super::{scope_verb_refusal, wait_frozen_outcome_error};
        use crate::principal::ScopeClass;

        assert!(wait_frozen_outcome_error("r1", Ok(true)).is_none());
        let (busy_msg, busy_code) = wait_frozen_outcome_error("r1", Ok(false)).unwrap();
        assert_eq!(busy_code, 3);
        assert!(busy_msg.starts_with("busy: "), "{busy_msg}");

        let (io_msg, io_code) =
            wait_frozen_outcome_error("r1", Err(std::io::Error::other("eio"))).unwrap();
        assert_eq!(io_code, 1);
        assert!(!io_msg.starts_with("busy:"), "{io_msg}");

        assert!(scope_verb_refusal("pause", ScopeClass::Outside, None, "r1").is_none());
        let (role_msg, role_code) =
            scope_verb_refusal("pause", ScopeClass::RoleScope, None, "r1").unwrap();
        assert_eq!(role_code, 2);
        assert!(role_msg.starts_with("forbidden_role: "), "{role_msg}");

        for cls in [
            ScopeClass::WorkerLeaf,
            ScopeClass::ControlOrTaskLeaf,
            ScopeClass::StartScope,
        ] {
            let (leaf_msg, leaf_code) = scope_verb_refusal("resume", cls, None, "r1").unwrap();
            assert_eq!(leaf_code, 2);
            assert!(leaf_msg.starts_with("forbidden_in_leaf: "), "{leaf_msg}");
        }

        let (err_msg, err_code) =
            scope_verb_refusal("resume", ScopeClass::Error, Some("bad root".into()), "r1").unwrap();
        assert_eq!(err_code, 1);
        assert!(err_msg.contains("bad root"), "{err_msg}");
    }

    #[test]
    fn resume_builds_and_appends_batch_for_three_unstarted_fanout_allocations() {
        use af_git::task::journal::{Intent, Journal, MANAGED_JOURNAL, Request};
        use af_git::task::{Allocation, Identity, Limits};
        use std::os::unix::fs::MetadataExt;

        #[derive(serde::Serialize)]
        struct PreparedFixture<'a> {
            schema: u32,
            intent: &'a Intent,
            allocation: &'a Allocation,
        }

        let base = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("af-resume-fanout3-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let common = base.join("common");
        let source = base.join("source.git");
        let run = "0192f3a4-5b6c-7000-8000-000000000010";
        let run_dir = common.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::create_dir_all(&source).unwrap();
        let parallel = af_core::graph::builtin("parallel", 1).unwrap();
        let expanded_digest = af_core::graph::expand(&parallel).digest();
        let actor = crate::start::controller_actor();

        let seed_branch = |branch: &str, generation: u32| -> (String, String, String, String) {
            let parent = base.join("alloc").join(branch);
            let jdir = parent.join(MANAGED_JOURNAL);
            let checkout = parent.join("checkout");
            let objects = checkout.join(".git/objects");
            std::fs::create_dir_all(&jdir).unwrap();
            std::fs::create_dir_all(&objects).unwrap();
            let id_of = |p: &std::path::Path| {
                let m = std::fs::metadata(p).unwrap();
                Identity {
                    dev: m.dev(),
                    ino: m.ino(),
                }
            };
            let base_oid = "a".repeat(40);
            let task_ref = format!("refs/heads/af/{run}/{branch}/head");
            let request = Request {
                common: source.clone(),
                parent: parent.clone(),
                name: "checkout".into(),
                generation,
                base: base_oid.clone(),
                branch: task_ref.clone(),
                limits: Limits {
                    bytes: 1024 * 1024,
                    files: 1000,
                },
            };
            let allocation = Allocation {
                root_identity: id_of(&checkout),
                git_identity: id_of(&checkout.join(".git")),
                objects_identity: id_of(&objects),
                controller_identity: id_of(&source),
                path: checkout.clone(),
                base: base_oid.clone(),
                branch: task_ref.clone(),
                controller_path: source.clone(),
            };
            let journal = Journal::open(&jdir).unwrap();
            let intent = journal.begin(request).unwrap();
            let prepared = PreparedFixture {
                schema: 1,
                intent: &intent,
                allocation: &allocation,
            };
            std::fs::write(
                jdir.join("prepared.json"),
                serde_json::to_vec(&prepared).unwrap(),
            )
            .unwrap();
            journal.publish(&intent, &allocation).unwrap();
            let digest =
                af_core::ledger::sha256_hex(&std::fs::read(jdir.join("manifest.json")).unwrap());
            (checkout.display().to_string(), base_oid, task_ref, digest)
        };
        let (p1, b1_oid, r1, d1) = seed_branch("b1", 1);
        let (p2, b2_oid, r2, d2) = seed_branch("b2", 2);
        let (p3, b3_oid, r3, d3) = seed_branch("b3", 3);

        let mut created = crate::start::record(
            "run.created",
            json!({
                "managed_worker": true,
                "kit_version": "x",
                "render_format": "r",
                "pricing_digest": "d",
                "prompt_protocol_digest": "d",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "b0",
                "cost": {"coverage": "c"},
            }),
            actor.clone(),
            None,
            None,
        );
        created.insert("run".into(), json!(run));
        let line = af_core::ledger::seal_genesis(run, created).unwrap();
        std::fs::write(run_dir.join("ledger.jsonl"), line).unwrap();

        let dir = crate::store::RunDir::open(&common, run).unwrap();
        let lock = dir.lock().unwrap();
        let seed_records = vec![
            (
                "bundle.pinned",
                None,
                None,
                json!({
                    "graph": {
                        "id": parallel.id,
                        "version": parallel.version,
                        "digest_source": "d",
                        "digest_expanded": expanded_digest,
                        "treatment_digest": "d",
                        "subgraphs": {},
                        "node_types": {},
                        "prompts": {},
                        "loader_format": "1",
                        "source": null,
                        "eval_status": "candidate",
                        "selected_by": "explicit",
                    },
                    "team": null,
                    "skills": {},
                    "skills_placements": {},
                    "profile": {
                        "stacks": [{
                            "id": "default",
                            "profile": "p",
                            "digest": "d",
                            "root": ".",
                            "provision_root": ".",
                            "depends_on": [],
                            "gates_always": false,
                            "selected_by": "explicit",
                            "overrides_team": false,
                            "ignored_overrides": [],
                            "signals": [],
                        }],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d",
                    },
                }),
            ),
            (
                "attempt.reserved",
                Some("work"),
                Some(1),
                json!({"task": "work", "attempt": 1, "nonce": "n0", "cause": "initial"}),
            ),
            (
                "worker.started",
                Some("work"),
                Some(1),
                json!({"kind": "spawned", "pid": 1}),
            ),
            (
                "attempt.reserved",
                Some("b1"),
                Some(1),
                json!({"task": "b1", "attempt": 1, "nonce": "nb1", "cause": "initial"}),
            ),
            (
                "managed.allocated",
                Some("b1"),
                Some(1),
                json!({
                    "generation": 1, "invocation": "i1", "attempt": 1, "path": p1,
                    "base_oid": b1_oid.clone(), "task_ref": r1,
                    "expected_integration": b1_oid, "manifest_digest": d1,
                }),
            ),
            (
                "attempt.reserved",
                Some("b2"),
                Some(1),
                json!({"task": "b2", "attempt": 1, "nonce": "nb2", "cause": "initial"}),
            ),
            (
                "managed.allocated",
                Some("b2"),
                Some(1),
                json!({
                    "generation": 2, "invocation": "i1", "attempt": 1, "path": p2,
                    "base_oid": b2_oid.clone(), "task_ref": r2,
                    "expected_integration": b2_oid, "manifest_digest": d2,
                }),
            ),
            (
                "attempt.reserved",
                Some("b3"),
                Some(1),
                json!({"task": "b3", "attempt": 1, "nonce": "nb3", "cause": "initial"}),
            ),
            (
                "managed.allocated",
                Some("b3"),
                Some(1),
                json!({
                    "generation": 3, "invocation": "i1", "attempt": 1, "path": p3,
                    "base_oid": b3_oid.clone(), "task_ref": r3,
                    "expected_integration": b3_oid, "manifest_digest": d3,
                }),
            ),
            ("run.paused", None, None, json!({"cause": "user"})),
        ];
        for (kind, task, attempt, payload) in seed_records {
            let tail = af_core::read(&dir.read_ledger_quiet().unwrap(), run)
                .ledger
                .tail_hash()
                .to_owned();
            let mut rec = crate::start::record(kind, payload, actor.clone(), task, attempt);
            rec.insert("run".into(), json!(run));
            assert!(dir.append_locked(&lock, rec, &tail).is_ok());
        }

        let read = af_core::read(&dir.read_ledger_quiet().unwrap(), run);
        assert_eq!(read.error, None);
        assert_eq!(
            crate::managed::unstarted_fanout_allocations(&read.ledger.records).len(),
            3
        );
        let super::ResumeBatch {
            records: resume_records,
            next_attempt,
        } = super::build_resume_records(&common, run, &read.ledger.records).unwrap();
        assert_eq!(next_attempt, 2);
        assert_eq!(resume_records.len(), 5);
        assert!(
            dir.append_batch_locked(&lock, resume_records, read.ledger.tail_hash())
                .is_ok()
        );

        let after = af_core::read(&dir.read_ledger_quiet().unwrap(), run);
        assert_eq!(after.error, None);
        assert_eq!(
            crate::scope::desired_state_checked(&dir, &after).unwrap(),
            crate::scope::DesiredState::Live
        );
        assert_eq!(
            crate::scope::latest_attempt_for_task(&after.ledger.records, "work"),
            Some(2)
        );
        for b in ["b1", "b2", "b3"] {
            assert_eq!(
                crate::scope::latest_attempt_for_task(&after.ledger.records, b),
                Some(2)
            );
        }
        let recovery = super::reconcile_recovery_list(
            &common,
            run,
            std::time::Instant::now() + std::time::Duration::from_secs(1),
        );
        assert!(recovery.contains(&"reconcile"), "{recovery:?}");
        drop(lock);
        let _ = std::fs::remove_dir_all(&base);
    }
}

#[cfg(test)]
mod target_changed_render_tests {
    use super::*;

    fn make_record(seq: u64, kind: &str, payload: Payload) -> Record {
        Record {
            seq,
            ts: "2026-11-23T00:00:00Z".to_owned(),
            kind: kind.to_owned(),
            task: None,
            attempt: None,
            actor: serde_json::from_value(json!({"kind": "controller"})).unwrap(),
            payload,
            hash: String::new(),
        }
    }

    #[test]
    fn target_changed_paths_requires_clean_latest_tree_and_live_run() {
        let base = "a".repeat(40);
        let head = "b".repeat(40);
        let tree_hash = "c".repeat(40);
        let clean_tree = |seq: u64, sha: &str, clean: bool| {
            make_record(
                seq,
                "evidence.tree",
                Payload::EvidenceTree(
                    serde_json::from_value(json!({
                        "sha": sha,
                        "clean": clean,
                        "diff": {"base_oid": base, "target_oid": sha},
                        "changed_paths": [".agent-flow/profiles/fixture.yaml"],
                        "changed_paths_digest": "d".repeat(64),
                        "changed_paths_truncated": false,
                        "tree_hash": tree_hash,
                    }))
                    .unwrap(),
                ),
            )
        };
        let flagged_integrity = make_record(
            2,
            "evidence.integrity",
            Payload::EvidenceIntegrity(
                serde_json::from_value(json!({
                    "sha": head,
                    "tree_hash": tree_hash,
                    "ok": false,
                    "flags": {
                        "verification_target_changed": {
                            "paths": [".agent-flow/profiles/fixture.yaml"]
                        }
                    }
                }))
                .unwrap(),
            ),
        );

        let flagged = vec![clean_tree(1, &head, true), flagged_integrity.clone()];
        assert_eq!(
            target_changed_paths(&flagged),
            Some(vec![".agent-flow/profiles/fixture.yaml".to_owned()])
        );

        let dirty_after = vec![
            clean_tree(1, &head, true),
            flagged_integrity.clone(),
            clean_tree(3, &head, false),
        ];
        assert_eq!(target_changed_paths(&dirty_after), None);

        let aborted_after = vec![
            clean_tree(1, &head, true),
            flagged_integrity.clone(),
            make_record(
                3,
                "run.aborted",
                Payload::RunAborted(
                    serde_json::from_value(json!({
                        "authorized_by": {"kind": "human", "channel": "chat"},
                        "recorded_by": {"kind": "agent", "host": "claude"},
                        "cause": "user",
                    }))
                    .unwrap(),
                ),
            ),
        ];
        assert_eq!(target_changed_paths(&aborted_after), None);

        let back_at_base = vec![clean_tree(1, &base, true), flagged_integrity];
        assert_eq!(target_changed_paths(&back_at_base), None);

        let exit = target_changed_exit("--worktree int-1", "0192f3a4-5b6c-7001-8000-000000000001");
        assert!(exit.contains("restore"));
        assert!(exit.contains("base"));
        assert!(exit.contains("rework"));
        assert!(exit.contains("graph_fuel"));
        assert!(exit.contains("af continue --worktree int-1"));
        assert!(exit.contains("af abort --run 0192f3a4-5b6c-7001-8000-000000000001"));
    }

    #[test]
    fn parse_continue_wait_max_and_mutual_exclusion() {
        let ok = parse_continue(&[
            "--run",
            "0192f3a4-5b6c-7001-8000-000000000001",
            "--wait-max",
            "0",
        ])
        .expect("wait-max 0 must parse");
        assert_eq!(ok.wait_max, Some(0));
        let ok_max = parse_continue(&["--wait-max", "86400"]).expect("wait-max limit must parse");
        assert_eq!(ok_max.wait_max, Some(86_400));

        for bad in [
            &["--wait-max"][..],
            &["--wait-max", "-1"][..],
            &["--wait-max", "1.5"][..],
            &["--wait-max", "86401"][..],
            &["--wait-max", "10", "--wait-max", "20"][..],
            &["--command", "echo hi", "--wait-max", "5"][..],
            &[
                "--resolve-command",
                "0192f3a4-5b6c-7001-8000-000000000001",
                "--wait-max",
                "5",
            ][..],
            &["--inspect-action", "approve", "--wait-max", "5"][..],
        ] {
            assert!(
                parse_continue(bad).is_none(),
                "expected rejection for {bad:?}"
            );
        }
    }

    #[test]
    fn lock_held_outcome_preserves_earlier_appended_seqs_and_detail() {
        let base = std::env::temp_dir().join(format!(
            "af-lock-held-appended-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let run = "0192f3a4-5b6c-7001-8000-0000000000d9";
        let run_dir = base.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();
        let raw = af_core::ledger::seal_genesis(
            run,
            serde_json::json!({
                "ts": "2026-11-24T00:00:00Z",
                "type": "run.created",
                "run": run,
                "schema": 1,
                "actor": {"kind": "controller"},
                "payload": {
                    "kit_version": crate::VERSION,
                    "render_format": "1",
                    "pricing_digest": "d".repeat(64),
                    "prompt_protocol_digest": "d".repeat(64),
                    "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": ["worker"]},
                    "enforcement": "none",
                    "integration_base_oid": "a".repeat(40),
                    "cost": {"coverage": "none"}
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        std::fs::write(run_dir.join("ledger.jsonl"), raw).unwrap();
        let dir = crate::store::RunDir::open(&base, run).unwrap();

        let (out_with, _) =
            lock_held_outcome(&dir, run, Some("int-run"), Principal::Human, &[7, 8]).unwrap();
        let first_line = out_with.lines().next().unwrap();
        let body: serde_json::Value = serde_json::from_str(first_line).unwrap();
        assert_eq!(body["appended"], serde_json::json!([7, 8]));
        assert!(out_with.contains("wrote 2 earlier record(s) before waiting"));

        let (out_empty, _) =
            lock_held_outcome(&dir, run, Some("int-run"), Principal::Human, &[]).unwrap();
        assert!(out_empty.contains("wrote nothing"));

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn d3_verify_launch_clears_wait_budget_so_subsequent_review_never_waits() {
        let budget = std::cell::RefCell::new(crate::attach::WaitBudget::new(15));
        assert!(budget.borrow().bounded());
        assert!(!budget.borrow().launched());

        budget.borrow_mut().mark_launched();

        assert!(budget.borrow().launched());
        assert!(!budget.borrow().bounded());
        assert!(budget.borrow().strict_deadline().is_none());
        assert!(budget.borrow_mut().next_lock_deadline().is_none());
    }

    #[test]
    fn d4_unlaunched_call_keeps_result_lock_bounded_when_lock_is_held() {
        let base = std::env::temp_dir().join(format!(
            "af-d4-bound-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let run = "0192f3a4-5b6c-7001-8000-0000000000d4";
        std::fs::create_dir_all(base.join("agent-flow/runs").join(run)).unwrap();
        let dir = crate::store::RunDir::open(&base, run).unwrap();
        let holder = dir.lock().unwrap();
        let budget = std::cell::RefCell::new(crate::attach::WaitBudget::from_deadline(Some(
            std::time::Instant::now() + std::time::Duration::from_millis(80),
        )));
        assert!(!budget.borrow().launched());
        let dl = budget.borrow().strict_deadline().unwrap();
        let started = std::time::Instant::now();
        let Err(err) = dir.try_lock_until(dl) else {
            panic!("expected timeout while run lock is held");
        };
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert!(started.elapsed() < std::time::Duration::from_secs(2));
        drop(holder);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn wait_for_verify_stays_alive_after_owner_dir_removal_until_verify_lands() {
        let base_raw = std::env::temp_dir().join(format!(
            "af-owner-race-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&base_raw).unwrap();
        let base = std::fs::canonicalize(&base_raw).unwrap();
        let common = base.join("common");
        let state_root = base.join("state");
        let run = "0192f3a4-5b6c-7001-8000-0000000000e2";
        let repo_id = "repo-race-test";
        let run_dir = common.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::create_dir_all(&state_root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for p in [&base, &state_root] {
                let _ = std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o700));
            }
        }
        std::fs::write(
            run_dir.join("scope.json"),
            serde_json::to_vec(&json!({
                "schema": 1,
                "root": base.join("scope-root").to_string_lossy(),
                "grade": "D",
                "state_root": state_root.to_string_lossy(),
            }))
            .unwrap(),
        )
        .unwrap();

        let head = "0000000000000000000000000000000000000002";
        let base_oid = "0000000000000000000000000000000000000001";
        let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
        let mut raw = Vec::new();
        let mut prev = af_core::GENESIS.to_owned();
        let append_one =
            |raw: &mut Vec<u8>, prev: &mut String, seq: u64, kind: &str, payload: Value| {
                let mut obj = Map::new();
                obj.insert("actor".into(), json!({"kind": "controller"}));
                obj.insert("payload".into(), payload);
                obj.insert("prev_hash".into(), json!(prev.as_str()));
                obj.insert("run".into(), json!(run));
                obj.insert("schema".into(), json!(1));
                obj.insert("seq".into(), json!(seq));
                obj.insert("ts".into(), json!("2026-11-24T00:00:00Z"));
                obj.insert("type".into(), json!(kind));
                let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(
                    &Value::Object(obj.clone()),
                ));
                obj.insert("hash".into(), json!(hash));
                raw.extend(af_core::ledger::canonical(&Value::Object(obj)));
                raw.push(b'\n');
                *prev = hash;
            };
        append_one(
            &mut raw,
            &mut prev,
            1,
            "run.created",
            json!({
                "kit_version": "2.0.0-alpha.2",
                "render_format": "1",
                "pricing_digest": "p",
                "prompt_protocol_digest": "pp",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": base_oid,
                "repo_id": repo_id,
                "cost": {"coverage": "none"},
            }),
        );
        append_one(
            &mut raw,
            &mut prev,
            2,
            "policy.pinned",
            json!({
                "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                "max_node_invocations": null,
                "provider_retry": {"max": 3, "backoff_s": [1]},
                "verify": {"rerun_on_fail": 1}, "changed_paths_max": 10,
            }),
        );
        append_one(
            &mut raw,
            &mut prev,
            3,
            "bundle.pinned",
            json!({
                "graph": {
                    "id": "core-stage1", "version": 1, "digest_source": "d",
                    "digest_expanded": digest, "treatment_digest": "d", "subgraphs": {},
                    "node_types": {}, "prompts": {}, "loader_format": "1",
                    "source": null, "eval_status": "candidate", "selected_by": "explicit",
                },
                "team": null, "skills": {}, "skills_placements": {},
                "profile": {
                    "stacks": [{
                        "id": "default",
                        "profile": "generic",
                        "digest": "d",
                        "root": ".",
                        "provision_root": ".",
                        "depends_on": [],
                        "gates_always": false,
                        "selected_by": "explicit",
                        "overrides_team": false,
                        "ignored_overrides": [],
                        "signals": [],
                    }],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d", "stacks_declaration_digest": "d",
                    "effective_digest": "d",
                },
            }),
        );
        append_one(
            &mut raw,
            &mut prev,
            4,
            "evidence.tree",
            json!({
                "sha": head,
                "clean": true,
                "diff": {"base_oid": base_oid, "target_oid": head},
                "changed_paths": ["flag.txt"],
                "changed_paths_digest": "d".repeat(64),
                "changed_paths_truncated": false,
                "tree_hash": head,
            }),
        );
        append_one(
            &mut raw,
            &mut prev,
            5,
            "node.entered",
            json!({
                "invocation": "inv-v",
                "path": "verify",
                "kind": "verify",
                "scope": "run",
                "cause": "start",
                "inputs": {},
            }),
        );
        append_one(
            &mut raw,
            &mut prev,
            6,
            "evidence.verify",
            json!({
                "sha": head,
                "tree_hash": head,
                "stack_id": "default",
                "result": "incomplete",
                "flaky": false,
            }),
        );
        let ledger_path = run_dir.join("ledger.jsonl");
        std::fs::write(&ledger_path, &raw).unwrap();

        let mut owner_proc = std::process::Command::new("sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let owner_pid = owner_proc.id();
        let owner_start = af_sandbox::supervise::start_time_of(owner_pid).unwrap();
        let job_dir = state_root.join("verify").join(repo_id).join(run).join("6");
        let ctl_dir = job_dir.join("ctl");
        std::fs::create_dir_all(&ctl_dir).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for p in [
                state_root.join("verify"),
                state_root.join("verify").join(repo_id),
                state_root.join("verify").join(repo_id).join(run),
                job_dir.clone(),
                ctl_dir.clone(),
            ] {
                let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o700));
            }
        }
        std::fs::write(
            ctl_dir.join("owner"),
            format!("{owner_pid}:{owner_start}\n"),
        )
        .unwrap();

        let mut raw_after = raw.clone();
        let mut prev_after = prev.clone();
        append_one(
            &mut raw_after,
            &mut prev_after,
            7,
            "evidence.verify",
            json!({
                "sha": head,
                "tree_hash": head,
                "stack_id": "default",
                "result": "green",
                "flaky": false,
            }),
        );

        let dir = crate::store::RunDir::open(&common, run).unwrap();
        let before_recs = af_core::read(&raw, run).ledger.records;
        let root = crate::verify::read_root(Some(&common), &before_recs, run).unwrap();
        assert_eq!(
            crate::verify::in_flight_owners(&root, &before_recs, head),
            vec![(owner_pid, owner_start)]
        );
        let before = af_core::next::fold(&before_recs).decide();
        assert!(matches!(before, Decision::Verify { .. }), "{before:?}");

        let job_dir_bg = job_dir.clone();
        let ledger_bg = ledger_path.clone();
        let writer = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(150));
            let _ = std::fs::remove_dir_all(&job_dir_bg);
            std::thread::sleep(std::time::Duration::from_millis(350));
            let tmp = ledger_bg.with_extension("tmp");
            std::fs::write(&tmp, &raw_after).unwrap();
            std::fs::rename(&tmp, &ledger_bg).unwrap();
        });

        let waited = super::wait_for_verify(
            &common,
            &dir,
            run,
            head,
            &before,
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        )
        .unwrap();
        writer.join().unwrap();
        let _ = owner_proc.kill();
        let _ = owner_proc.wait();
        assert_eq!(waited, crate::attach::Waited::Settled);
        let _ = std::fs::remove_dir_all(&base);
    }
}
