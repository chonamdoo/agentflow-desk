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

use std::io;
use std::path::{Path, PathBuf};

use af_core::ledger::Record;
use af_core::record::{Payload, WsState};
use af_core::{Blocked, Decision};
use af_install::kitjson::Installed;
use serde_json::{Map, Value, json};

use crate::gitctl::Ctl;
use crate::observe;
use crate::principal::{self, Principal};
use crate::project;
use crate::runsel::{self, Implicit, RunView};
use crate::store::{AppendError, RunDir, RunLock};
use crate::{VERSION, claim, line, start, verify};

type Outcome = Result<(String, u8), (String, u8)>;

// --- selection ---------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct Select {
    pub run: Option<String>,
    pub worktree: Option<String>,
}

struct Where {
    location: af_git::Location,
    leader: PathBuf,
    common: PathBuf,
}

fn here() -> Result<Where, (String, u8)> {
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
fn resolve(
    w: &Where,
    views: &[RunView],
    sel: &Select,
    required: bool,
) -> Result<Option<String>, (String, u8)> {
    if let Some(name) = &sel.worktree {
        let Some(view) = runsel::by_worktree(views, name) else {
            return Err((
                format!(
                    "no run has the integration workspace {name:?} (an int ws is named int-<run>)"
                ),
                2,
            ));
        };
        if sel.run.as_ref().is_some_and(|r| *r != view.run) {
            return Err((
                format!("--run and --worktree {name} name different runs"),
                2,
            ));
        }
        return Ok(Some(view.run.clone()));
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

/// `_foreign_checkout_target` (§6, #370·#371): inside a linked checkout a
/// run's ledger allocates, only that run may be named.
fn refuse_foreign(w: &Where, views: &[RunView], run: &str) -> Result<(), (String, u8)> {
    if !w.location.linked {
        return Ok(());
    }
    match runsel::by_checkout(views, &w.location.top) {
        Some(owner) if owner.run != run => Err((
            format!(
                "run {run} is not the run of this checkout ({}); name it from the leader checkout — nothing was written",
                w.location.top.display()
            ),
            2,
        )),
        _ => Ok(()),
    }
}

fn open_run(common: &Path, run: &str) -> Result<RunDir, (String, u8)> {
    match RunDir::open(common, run) {
        Ok(dir) => Ok(dir),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Err((format!("no such run: {run}"), 2)),
        Err(e) => Err((format!("cannot open run {run}: {e}"), 1)),
    }
}

fn ctl(common: &Path) -> Option<Ctl> {
    match af_install::self_installation() {
        Some(Installed::Present(record)) => Ctl::from_record(&record, common),
        _ => None,
    }
}

fn pinned_kit(records: &[Record]) -> Option<String> {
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

/// `same | mismatch | none` of the bundle copy against its pin (#224).
fn bundle_state(dir: &RunDir, records: &[Record]) -> &'static str {
    let Some(pinned) = bundle_digest(records) else {
        return "none";
    };
    match dir.read_in("bundle", "composition.yaml") {
        Ok(Some(bytes)) if af_core::ledger::sha256_hex(&bytes) == pinned => "same",
        Ok(Some(_)) | Err(_) => "mismatch",
        Ok(None) if dir.has("bundle") => "mismatch",
        Ok(None) => "none",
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

/// The int ws as it is now: present (with its registration), absent, or
/// replaced (registered again under a different identity than the claim).
fn ws_now(
    common: &Path,
    leader: &Path,
    run: &str,
    path: &Path,
) -> (WsState, Option<af_boundary::repo::Registration>) {
    let Some(reg) = af_boundary::repo::registration(common, path) else {
        return (WsState::Absent, None);
    };
    let claimed = std::fs::read(claim::path(leader, run))
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if let Some(c) = claimed {
        let id = &c["checkout_identity"];
        if id["ino"].as_u64().is_some_and(|ino| ino != reg.ino)
            || id["dev"].as_u64().is_some_and(|dev| dev != reg.dev)
        {
            return (WsState::Replaced, Some(reg));
        }
    }
    (WsState::Present, Some(reg))
}

fn read_records(dir: &RunDir) -> Result<af_core::Read, (String, u8)> {
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    Ok(af_core::read(&bytes, dir.run()))
}

fn secret(dir: &RunDir) -> Option<Vec<u8>> {
    dir.read_sidecar("secret").ok().flatten()
}

fn token_of(dir: &RunDir, run: &str, records: &[Record]) -> Option<String> {
    let (_, digest) = project::latest_report(records)?;
    Some(af_core::token::approval_token(&secret(dir)?, run, &digest))
}

// --- continue --------------------------------------------------------------------------

#[derive(Debug, Default)]
pub struct ContinueOpts {
    pub select: Select,
    pub take_over: bool,
    pub approve: Option<String>,
    pub clear_stale_lock: bool,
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
            "--take-over" if !o.take_over => o.take_over = true,
            "--clear-stale-lock" if !o.clear_stale_lock => o.clear_stale_lock = true,
            _ => return None,
        }
        i += 1;
    }
    Some(o)
}

struct Writer<'a> {
    dir: &'a RunDir,
    /// The run lock; released only around the controller verify (PR 10),
    /// whose long work runs outside it.
    lock: Option<RunLock>,
    run: String,
    records: Vec<Record>,
    appended: Vec<u64>,
}

impl Writer<'_> {
    fn lock(&self) -> &RunLock {
        self.lock.as_ref().expect("the run lock is held")
    }

    fn release(&mut self) {
        self.lock = None;
    }

    fn acquire(&mut self) -> Result<(), (String, u8)> {
        self.lock = Some(self.dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?);
        self.reload()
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
        Ok(())
    }

    fn push(&mut self, mut record: Map<String, Value>) -> Result<u64, (String, u8)> {
        record.insert("run".into(), json!(self.run));
        let tail = self
            .records
            .last()
            .map_or(af_core::GENESIS.to_owned(), |r| r.hash.clone());
        match self.dir.append_locked(self.lock(), record, &tail) {
            Ok(seq) => {
                self.appended.push(seq);
                self.reload()?;
                Ok(seq)
            }
            Err(AppendError::Conflict) => Err((
                "the ledger changed under the run lock; nothing more appended".to_owned(),
                1,
            )),
            Err(AppendError::Io(e)) => Err((format!("cannot append: {e}"), 1)),
        }
    }
}

fn rec(kind: &str, payload: Value, task: Option<&str>, attempt: Option<u64>) -> Map<String, Value> {
    start::record(kind, payload, start::controller_actor(), task, attempt)
}

fn latest_attempt(records: &[Record]) -> Option<(String, u64)> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) => Some((a.task.clone(), a.attempt)),
        _ => None,
    })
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

pub fn continue_cmd(opts: &ContinueOpts) -> Outcome {
    let w = here()?;
    let views = runsel::all(&w.leader, &w.common);
    if opts.take_over && opts.select.worktree.is_none() {
        return Err((
            "--take-over takes over one int ws: name it with --worktree int-<run> — nothing was written".to_owned(),
            2,
        ));
    }
    let run = resolve(&w, &views, &opts.select, true)?.expect("required");
    refuse_foreign(&w, &views, &run)?;
    let dir = open_run(&w.common, &run)?;
    let read = read_records(&dir)?;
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
    let principal = principal::derive(false);
    let ctl = ctl(&w.common);
    let ws = runsel::integration_ws(&read.ledger.records);
    let has_baseline = !observe::observations(&read.ledger.records).is_empty();
    // The long git observation happens outside the run lock (§5 "쓰기").
    let measured = match (&ctl, has_baseline && !runsel::ended(&read.ledger.records)) {
        (Some(ctl), true) => Some(observe::measure(&w.leader, &w.common, ctl)),
        (None, true) => Some(Err("git is not pinned".to_owned())),
        _ => None,
    };
    let lock = dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?;
    let mut wr = Writer {
        dir: &dir,
        lock: Some(lock),
        run: run.clone(),
        records: Vec::new(),
        appended: Vec::new(),
    };
    wr.reload()?;
    let _ = &wr.run;
    let mut observed = Map::new();
    if runsel::ended(&wr.records) {
        let released = claim::release(&w.leader, &run)
            .map_err(|e| (format!("cannot release the claim: {e}"), 1))?;
        let decision = af_core::decide_read(&read_records(&dir)?);
        return Ok((
            line(
                &json!({"run": run, "decision": decision, "appended": [], "claim_released": released}),
            ),
            crate::exit_code(&decision),
        ));
    }
    let mut obs_block: Option<Blocked> = None;

    // --clear-stale-lock preconditions first: a refusal writes nothing.
    let mut clear: Option<(String, PathBuf, u64, u64)> = None;
    if opts.clear_stale_lock {
        let Some((name, path, true, _)) = ws.clone() else {
            return Err((format!("run {run} has no live integration workspace"), 2));
        };
        let (entry, lock_path) = index_lock(&w.common, &name, &path);
        if let Ok(meta) = std::fs::symlink_metadata(&lock_path) {
            if !meta.is_file() {
                return Err((
                    format!(
                        "{} is not a regular file — not removed",
                        lock_path.display()
                    ),
                    2,
                ));
            }
            let Some(min) = stale_lock_min_age(&wr.records) else {
                return Err((
                    format!(
                        "run {run} pins no policy.stale_lock_min_age_s: --clear-stale-lock is off for it"
                    ),
                    2,
                ));
            };
            use std::os::unix::fs::MetadataExt;
            let mtime = u64::try_from(meta.mtime()).unwrap_or(0);
            let age = now_secs().saturating_sub(mtime);
            if age < min {
                return Err((
                    format!(
                        "{} is younger than policy.stale_lock_min_age_s ({age}s < {min}s): a git process may \
                         still hold it — not removed",
                        lock_path.display()
                    ),
                    2,
                ));
            }
            clear = Some((
                format!("worktrees/{entry}/index.lock"),
                lock_path,
                mtime,
                age,
            ));
        }
    }

    // The int ws and its claim (D-M16: the claim is the ledger's projection).
    if let Some((name, path, true, seq)) = ws.clone() {
        let (state, reg) = ws_now(&w.common, &w.leader, &run, &path);
        if state != latest_ws_state(&wr.records, &name) {
            let identity = reg
                .as_ref()
                .map_or_else(String::new, |r| format!("{}:{}:{}", r.entry, r.dev, r.ino));
            wr.push(rec(
                "ws.observed",
                json!({"ws": name, "state": state, "identity": identity}),
                None,
                None,
            ))?;
        }
        observed.insert("ws".into(), json!(state));
        if state == WsState::Present
            && !claim::exists(&w.leader, &run)
            && let Some(reg) = reg
        {
            let bytes = claim::body(&run, &name, &path, &reg, seq);
            claim::publish(&w.leader, &run, &bytes)
                .map_err(|e| (format!("cannot re-create the claim of run {run}: {e}"), 1))?;
            observed.insert("claim".into(), json!("recreated"));
        }
    }

    // The int ws tree (§9 evidence.tree): controller-computed changed paths.
    if let (Some((_, path, true, _)), Some(ctl)) = (ws.as_ref(), ctl.as_ref())
        && observed.get("ws") == Some(&json!(WsState::Present))
    {
        match verify::observe_tree(ctl, path, &wr.records) {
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
            Err(_) => {
                observed.insert("tree".into(), json!("unmeasured"));
            }
        }
    }

    // The bundle copy (#224).
    let bundle = bundle_state(&dir, &wr.records);
    observed.insert("bundle".into(), json!(bundle));
    if bundle == "mismatch" {
        obs_block = Some(Blocked::BundleInvalid);
    }

    // The leader's three axes.
    match (&measured, &ctl) {
        (Some(Ok(m)), Some(ctl)) => {
            let latest = observe::observations(&wr.records).last().copied().cloned();
            let accepted = observe::accepted(&dir, &wr.records);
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
                Err(_) => {
                    obs_block.get_or_insert(Blocked::DriftUnmeasured);
                    observed.insert("leader".into(), json!("unmeasured"));
                }
                Ok(drift) => {
                    if observe::differs(latest.as_ref(), m, drift) {
                        let n = observe::observations(&wr.records).len() as u64 + 1;
                        if drift.is_none() {
                            let bytes = serde_json::to_vec(&m.snapshot).expect("serialises");
                            dir.write_in(
                                wr.lock(),
                                observe::SIDECAR_DIR,
                                &format!("{n}.json"),
                                &bytes,
                            )
                            .map_err(|e| (format!("cannot keep the leader snapshot: {e}"), 1))?;
                        }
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
        (Some(_), _) => {
            obs_block.get_or_insert(Blocked::DriftUnmeasured);
            observed.insert("leader".into(), json!("unmeasured"));
        }
        (None, _) => {
            observed.insert("leader".into(), json!("none"));
        }
    }

    // --clear-stale-lock (v2.10 high 10): one file, under the ledger lock.
    if let Some((rel, lock_path, mtime, age)) = clear {
        match std::fs::remove_file(&lock_path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err((format!("cannot remove {}: {e}", lock_path.display()), 1)),
        }
        let attempt = latest_attempt(&wr.records).map_or(0, |(_, a)| a);
        let name = ws.as_ref().map(|w| w.0.clone()).unwrap_or_default();
        wr.push(rec(
            "ws.lock_cleared",
            json!({"ws": name, "path": rel, "mtime": mtime, "age_s": age, "attempt": attempt}),
            None,
            None,
        ))?;
    }

    // --take-over (U1): the attempt rotation is the single commit point.
    let mut takeover_line = None;
    if opts.take_over {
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
        wr.push(rec("attempt.reserved", payload, Some(&task), Some(next)))?;
        wr.push(rec(
            "cost.call",
            start::host_cost_call(next),
            Some(&task),
            Some(next),
        ))?;
        takeover_line = Some(format!(
            "{next}:{}",
            af_core::ledger::sha256_hex(nonce.as_bytes())
        ));
    }

    let decide = |records: &[Record]| {
        let ledger = {
            let mut state = af_core::next::State::default();
            for r in records {
                state.apply(r);
            }
            state.decide()
        };
        match &obs_block {
            Some(b) => Decision::Blocked(b.clone()),
            None => ledger,
        }
    };
    let mut decision = decide(&wr.records);
    let mut approval_refused = false;
    if let Some(token) = &opts.approve {
        // The token approves exactly the recorded report it was issued for,
        // only while that report blocks, only for a human principal (§5·§7.2).
        let report = project::latest_report(&wr.records);
        let valid = obs_block.is_none()
            && decision == Decision::Blocked(Blocked::LeaderStatusDrift)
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
                decision = decide(&wr.records);
            }
            _ => approval_refused = true,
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
    ) || matches!(&decision, Decision::Blocked(Blocked::GraphDeclared { node, key })
        if node == "verify" && key == "error");
    if obs_block.is_none()
        && reevaluate
        && let (Some((sha, stacks)), Some(ctl), Some(Installed::Present(record))) = (
            af_core::next::verify_job(&wr.records),
            ctl.as_ref(),
            af_install::self_installation(),
        )
    {
        let records = wr.records.clone();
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
            protect,
        };
        let ran = verify::run(&cx, &records, &sha, &stacks);
        wr.acquire()?;
        let after: Vec<u64> = wr
            .records
            .iter()
            .skip(records.len())
            .map(|r| r.seq)
            .collect();
        wr.appended.extend(after);
        if ran? {
            observed.insert("verify".into(), json!("ran"));
            decision = decide(&wr.records);
        } else {
            // The pinned profile copy is missing or not the pinned profile.
            observed.insert("verify".into(), json!("profile_copy_invalid"));
            verify_block = true;
            decision = Decision::Blocked(Blocked::BundleInvalid);
        }
    }
    if obs_block.is_none() && !verify_block {
        let column = af_core::column(&wr.records);
        let repeated = standing && decision == before_verify;
        if !repeated && af_core::needs_blocked_record(&wr.records, &column, &decision) {
            let blocked = match &decision {
                Decision::Blocked(b) => b.clone(),
                _ => unreachable!("blocked"),
            };
            wr.push(rec(
                "run.blocked",
                serde_json::to_value(&blocked).expect("serialises"),
                None,
                None,
            ))?;
        }
    }
    let records = wr.records.clone();
    let appended = wr.appended.clone();
    wr.release();
    let mut out = line(&json!({
        "run": run,
        "decision": decision,
        "appended": appended,
        "observed": observed,
    }));
    if let Some((name, _, _, _)) = &ws {
        let token = (principal == Principal::Human)
            .then(|| token_of(&dir, &run, &records))
            .flatten();
        let status = project::status_json(&run, name, &records, &decision, token.as_deref());
        out.push_str(&project::v1_lines(&status));
        if let Some(t) = takeover_line {
            out.push_str(&format!("binding_takeover: {t}\n"));
        }
    }
    let code = if approval_refused {
        let _ = std::io::Write::write_all(
            &mut std::io::stderr().lock(),
            b"af: the approval token does not approve the current report (refused; nothing recorded)\n",
        );
        2
    } else {
        crate::exit_code(&decision)
    };
    Ok((out, code))
}

// --- status ------------------------------------------------------------------------------

pub fn parse_status(args: &[&str]) -> Option<Select> {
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

fn row_projection(row: &mut Value, view: &RunView, w: &Where, now: i64) {
    let Some(records) = view.records.as_deref() else {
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
    if let Some(bundle) = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(b),
        _ => None,
    }) {
        row["composition"] = json!(format!("{}@{}", bundle.graph.id, bundle.graph.version));
        row["stacks"] = json!(
            bundle
                .profile
                .stacks
                .iter()
                .map(|s| json!({"id": s.id, "profile": s.profile, "root": s.root, "selected_by": s.selected_by}))
                .collect::<Vec<_>>()
        );
        let digests: Map<String, Value> = bundle
            .profile
            .stacks
            .iter()
            .map(|s| (s.id.clone(), json!(s.digest)))
            .collect();
        row["profile_digests"] = Value::Object(digests);
    }
    if let Some((name, path)) = &view.ws {
        let present = af_boundary::repo::registration(&w.common, path).is_some();
        row["ws"] = json!({"name": name, "path": path.to_string_lossy(), "present": present, "live": view.ws_live});
        row["next_command"] = json!(
            project::next_command(name, &decision).map(|_| format!("af status --worktree {name}"))
        );
        let (_, lock) = index_lock(&w.common, name, path);
        row["stale_index_lock"] = match std::fs::symlink_metadata(&lock) {
            Ok(meta) => {
                use std::os::unix::fs::MetadataExt;
                json!({
                    "path": lock.to_string_lossy(),
                    "age_s": now.saturating_sub(meta.mtime()).max(0),
                    "command": format!("af continue --worktree {name} --clear-stale-lock"),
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
    row["block_count"] = json!(project::block_count(records));
    row["kit_version"] = json!({"running": VERSION, "pinned": pinned_kit(records)});
    if view.claim && !view.active {
        row["hint"] = json!(format!(
            "the run ended but its claim remains (stale) — `af continue --run {0}` or `af abort --run {0}` removes it",
            view.run
        ));
    }
}

pub fn status_cmd(sel: &Select) -> Outcome {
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
            now_obs.insert("bundle".into(), json!(bundle_state(&dir, records)));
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
            let principal = principal::derive(false);
            let token = (principal == Principal::Human)
                .then(|| token_of(&dir, run, records))
                .flatten();
            let status = project::status_json(run, name, records, &decision, token.as_deref());
            tail = project::v1_lines(&status);
        }
        if let Some(rows) = report["runs"].as_array_mut()
            && let Some(row) = rows.iter_mut().find(|r| r["run"] == json!(run))
        {
            row["observed_now"] = Value::Object(now_obs);
            row["next_command"] = json!(project::next_command(name, &decision));
        }
    }
    let mut out = line(&report);
    out.push_str(&tail);
    Ok((out, 0))
}

// --- abort ---------------------------------------------------------------------------------

pub fn parse_abort(args: &[&str]) -> Option<Select> {
    match args {
        [] => Some(Select::default()),
        ["--run", id] if runsel::is_uuidv7(id) => Some(Select {
            run: Some((*id).to_owned()),
            worktree: None,
        }),
        _ => None,
    }
}

fn aborted_record(run: &str, principal: Principal) -> Map<String, Value> {
    let actor = json!({"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}});
    let mut record = start::record(
        "run.aborted",
        json!({"authorized_by": principal.authorized_by(), "recorded_by": {"kind": "controller"}}),
        actor,
        None,
        None,
    );
    record.insert("run".into(), json!(run));
    record
}

/// Seal the damaged ledger into the user state root archive
/// (`archive/<repo_id>/<run>/{ledger.jsonl, seal.json}`, digest-sealed,
/// `corrupt: true`); `None` when the state root cannot be determined.
fn seal_archive(
    common: &Path,
    run: &str,
    bytes: &[u8],
    last_valid: &str,
    valid: usize,
) -> Option<PathBuf> {
    let state =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok()?;
    let dir = state.join("archive").join(start::repo_id(common)).join(run);
    let seal = json!({
        "run": run,
        "corrupt": true,
        "sha256": af_core::ledger::sha256_hex(bytes),
        "last_valid_hash": last_valid,
        "valid_records": valid,
        "ts": crate::now_rfc3339(),
    });
    let result = (|| -> io::Result<()> {
        use std::os::unix::fs::PermissionsExt;
        for d in [
            state.clone(),
            state.join("archive"),
            state.join("archive").join(start::repo_id(common)),
            dir.clone(),
        ] {
            if std::fs::symlink_metadata(&d).is_err() {
                std::fs::create_dir(&d)?;
                std::fs::set_permissions(&d, std::fs::Permissions::from_mode(0o700))?;
            }
        }
        if !dir.join("ledger.jsonl").exists() {
            std::fs::write(dir.join("ledger.jsonl"), bytes)?;
        }
        std::fs::write(dir.join("seal.json"), line(&seal))?;
        Ok(())
    })();
    result.ok().map(|()| dir)
}

/// `abort [--run <id>]` (design §6·§14.1). From the leader any run of the
/// repository; from a linked checkout only the run its ledger allocates
/// (#371·#372, INV-8). A damaged ledger is never modified (INV-6): its bytes
/// are kept beside it and sealed into the archive, and the sidecar terminal
/// marker `aborted.json` is written. All under the run lock.
pub fn abort_cmd(sel: &Select) -> Outcome {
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
            return Ok((
                line(
                    &json!({"run": run, "action": "claim_released", "appended": [], "claim_released": released}),
                ),
                0,
            ));
        }
        Err(e) => return Err((format!("cannot open run {run}: {e}"), 1)),
    };
    if w.location.linked
        && runsel::by_checkout(&views, &w.location.top).is_none_or(|v| v.run != run)
    {
        return foreign();
    }
    let principal = principal::derive(false);
    let lock = dir.lock().map_err(|e| (format!("run lock: {e}"), 1))?;
    let bytes = dir
        .read_ledger()
        .map_err(|e| (format!("cannot read ledger: {e}"), 1))?;
    let read = af_core::read(&bytes, &run);
    let mut appended = Vec::new();
    let mut archive = None;
    let action = if read.error.is_some() {
        if dir.has("aborted.json") {
            "already_aborted"
        } else {
            if !dir.has("ledger.corrupt.jsonl") {
                dir.write_sidecar(&lock, "ledger.corrupt.jsonl", &bytes)
                    .map_err(|e| (format!("cannot archive the ledger: {e}"), 1))?;
            }
            archive = seal_archive(
                &w.common,
                &run,
                &bytes,
                read.ledger.tail_hash(),
                read.ledger.records.len(),
            );
            let marker = json!({
                "run": run,
                "last_valid_hash": read.ledger.tail_hash(),
                "valid_records": read.ledger.records.len(),
                "corrupt": true,
                "archive": "ledger.corrupt.jsonl",
                "sealed": archive.as_ref().map(|p| p.to_string_lossy().into_owned()),
                "ts": crate::now_rfc3339(),
            });
            dir.write_sidecar(&lock, "aborted.json", line(&marker).as_bytes())
                .map_err(|e| (format!("cannot write aborted.json: {e}"), 1))?;
            "marker_written"
        }
    } else if runsel::ended(&read.ledger.records) {
        "already_ended"
    } else {
        match dir.append_locked(
            &lock,
            aborted_record(&run, principal),
            read.ledger.tail_hash(),
        ) {
            Ok(seq) => {
                appended.push(seq);
                "recorded"
            }
            Err(AppendError::Conflict) => {
                return Err((
                    "the ledger changed under the run lock; nothing appended".to_owned(),
                    1,
                ));
            }
            Err(AppendError::Io(e)) => return Err((format!("cannot append: {e}"), 1)),
        }
    };
    let released = claim::release(&w.leader, &run)
        .map_err(|e| (format!("cannot release the claim: {e}"), 1))?;
    drop(lock);
    let mut body =
        json!({"run": run, "action": action, "appended": appended, "claim_released": released});
    if action == "marker_written" {
        // The sealed archive of a damaged ledger (`null`: no state root).
        body["archive"] = json!(archive.map(|p| p.to_string_lossy().into_owned()));
    }
    Ok((line(&body), 0))
}
