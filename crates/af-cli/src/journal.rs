//! The start journal `<common>/agent-flow/starts/<run>.json` (design §6·§14.1
//! v2.10.10·v2.10.11, Codex 4·B5, re-review X1·X2·X4).
//!
//! `start` writes its journal under the workspace-creation lock before any
//! external effect and records each effect's *intent* before taking it (the
//! branch, the checkout, the central dirs, the adopted checkout's
//! `.agent-flow/` and SPEC, the run directory, the claim).
//!
//! - **Commit point (X1)**: the durable genesis ledger. Before it, a failed
//!   or killed start is undone from its journal. After it the run exists
//!   (INV-6, `continue` re-creates the claim, D-M16): another process never
//!   removes its ledger, run directory or ws — it only closes the journal.
//!   Only the failing `start` itself undoes a run whose ledger is still its
//!   genesis bytes, under the run lock.
//! - **Validation (X2)**: every field is checked against what the run id,
//!   the state root and the repo id derive before anything is acted on; a
//!   journal that does not verify is `damaged` and never acted on.
//! - **Safety (X4)**: another process's undo removes an orphan ws only while
//!   it is at its base with no change beyond the files `start` carried, and
//!   the branch only while it points at the base; what it keeps is reported.
//! - **Isolation and closing (X4, INV-8·INV-9)**: a journal that could not
//!   be undone, or is damaged, is a report item of its own run only — it
//!   never stops another `start`; `af abort --run <id>` closes it (undoing
//!   what is safe, reporting what it left).

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::claim;
use crate::gitctl::Ctl;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Journal {
    pub run: String,
    pub ws_name: String,
    pub ws: String,
    pub branch: String,
    pub base: String,
    pub reuse: bool,
    #[serde(default)]
    pub dirs: Vec<String>,
    #[serde(default)]
    pub branch_created: bool,
    #[serde(default)]
    pub worktree_added: bool,
    #[serde(default)]
    pub carried: Vec<String>,
    #[serde(default)]
    pub agent_flow_dir: bool,
    #[serde(default)]
    pub spec_digest: Option<String>,
    #[serde(default)]
    pub run_dir: bool,
    #[serde(default)]
    pub genesis_digest: Option<String>,
    #[serde(default)]
    pub claim: bool,
    /// Why the last undo by another process kept something (report only).
    #[serde(default)]
    pub last_error: Option<String>,
}

pub fn dir(common: &Path) -> PathBuf {
    common.join("agent-flow").join("starts")
}

fn path(common: &Path, run: &str) -> PathBuf {
    dir(common).join(format!("{run}.json"))
}

/// The workspace-creation lock file (T6).
pub fn lock_path(common: &Path) -> PathBuf {
    common.join("agent-flow").join("worktree-create.lock")
}

/// Who undoes a journal.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// The failing `start` itself (it alone may undo a genesis-only run).
    InProcess,
    /// Another `start` recovering a dead one: undo what is safe, keep the
    /// journal when something is kept.
    Recovery,
    /// `af abort --run <id>`: undo what is safe, then close the journal.
    Abort,
}

/// What an undo did.
#[derive(Debug, Default)]
pub struct Undone {
    /// The genesis ledger exists: the run is committed, nothing was undone.
    pub committed: bool,
    pub undone: Vec<String>,
    /// What was kept (with why) or failed.
    pub left: Vec<String>,
}

/// The values a journal of `run` must carry (X2).
pub struct Expect {
    pub leader: PathBuf,
    pub common: PathBuf,
    pub central: Option<PathBuf>,
    pub state: Option<PathBuf>,
}

impl Expect {
    pub fn of(leader: &Path, common: &Path) -> Expect {
        let state =
            af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
        let repo = af_install::repoid::read(common).ok();
        let central = match (&state, repo) {
            (Some(s), Some(r)) => Some(s.join("worktrees").join(r)),
            _ => None,
        };
        Expect {
            leader: leader.to_path_buf(),
            common: common.to_path_buf(),
            central,
            state,
        }
    }

    /// The central ws path of `run`, when derivable.
    pub fn ws_of(&self, run: &str) -> Option<PathBuf> {
        self.central.as_ref().map(|c| c.join(format!("int-{run}")))
    }
}

fn is_oid(s: &str) -> bool {
    matches!(s.len(), 40 | 64)
        && s.bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

impl Journal {
    /// Every field against what the run id derives (X2); `Err(why)` = damaged.
    pub fn validate(&self, run: &str, expect: &Expect) -> Result<(), String> {
        if self.run != run || !crate::runsel::is_uuidv7(run) {
            return Err("the journal names another run".into());
        }
        if self.ws_name != format!("int-{run}") {
            return Err(format!("ws_name is not int-{run}"));
        }
        if !is_oid(&self.base) {
            return Err("base is not an object id".into());
        }
        if self
            .spec_digest
            .as_ref()
            .is_some_and(|d| d.len() != 64 || !d.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            return Err("spec_digest is not a digest".into());
        }
        if self.reuse {
            if self.branch_created || self.worktree_added || !self.dirs.is_empty() {
                return Err("an adopting start creates no branch, checkout or directory".into());
            }
            let ws = canonical(Path::new(&self.ws));
            let registered = af_boundary::repo::checkouts(&expect.leader, &expect.common);
            if ws == canonical(&expect.leader) || !registered.contains(&ws) {
                return Err("ws is not a linked checkout of this repository".into());
            }
            return Ok(());
        }
        if self.branch != format!("refs/heads/int-{run}") {
            return Err(format!("branch is not refs/heads/int-{run}"));
        }
        let Some(ws) = expect.ws_of(run) else {
            return Err(
                "the central workspace root cannot be derived (state root or repo-id)".into(),
            );
        };
        if Path::new(&self.ws) != ws {
            return Err(format!("ws is not {}", ws.display()));
        }
        let allowed: Vec<PathBuf> = match (&expect.state, &expect.central) {
            (Some(s), Some(c)) => vec![s.clone(), s.join("worktrees"), c.clone()],
            _ => Vec::new(),
        };
        if let Some(d) = self
            .dirs
            .iter()
            .find(|d| !allowed.contains(&PathBuf::from(d)))
        {
            return Err(format!("dirs names {d}, outside the central root"));
        }
        if self
            .carried
            .iter()
            .any(|c| c.starts_with('/') || c.split('/').any(|p| p == ".." || p.is_empty()))
        {
            return Err("carried names a path outside the workspace".into());
        }
        Ok(())
    }

    /// Write the journal atomically (`O_EXCL` temporary + fsync + rename).
    pub fn save(&self, common: &Path) -> io::Result<()> {
        let directory = dir(common);
        match fs::create_dir(&directory) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e),
        }
        let meta = fs::symlink_metadata(&directory)?;
        if !meta.is_dir() {
            return Err(io::Error::other(format!(
                "{} is not a directory",
                directory.display()
            )));
        }
        let tmp = directory.join(format!(".{}.tmp-{}", self.run, std::process::id()));
        let _ = fs::remove_file(&tmp);
        let result = (|| -> io::Result<()> {
            let mut file = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
                .open(&tmp)?;
            let mut bytes = serde_json::to_vec(self).expect("journal serialises");
            bytes.push(b'\n');
            file.write_all(&bytes)?;
            file.sync_all()?;
            fs::rename(&tmp, path(common, &self.run))?;
            if let Ok(d) = fs::File::open(&directory) {
                let _ = d.sync_all();
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// The journal is done (the start completed, or its undo closed it).
    pub fn finish(&self, common: &Path) -> io::Result<()> {
        remove(common, &self.run)
    }

    /// Whether the orphan ws has work: HEAD off its base, or any change
    /// beyond the files `start` carried into it.
    fn has_work(&self, ctl: &Ctl, ws: &Path) -> Result<bool, String> {
        let head = ctl.commit_of(ws, "HEAD").map_err(|e| format!("git: {e}"))?;
        if head.as_deref() != Some(self.base.as_str()) {
            return Ok(true);
        }
        let out = ctl
            .observe(
                ws,
                &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            )
            .map_err(|e| format!("git status: {e}"))?;
        let mut entries = out.split(|b| *b == 0).filter(|e| !e.is_empty());
        let mut changed = false;
        while let Some(entry) = entries.next() {
            let text = String::from_utf8_lossy(entry);
            let (code, rel) = text.split_at(text.len().min(3));
            if code.starts_with('R') || code.starts_with('C') {
                entries.next(); // the rename source
            }
            if !(code == "?? " && self.carried.iter().any(|c| c == rel)) {
                changed = true;
            }
        }
        Ok(changed)
    }

    /// Undo what the journal names (newest first) as `mode` allows.
    pub fn undo(&self, ctl: &Ctl, leader: &Path, common: &Path, mode: Mode) -> Undone {
        let mut report = Undone::default();
        let ws = Path::new(&self.ws);
        let runs = common.join("agent-flow").join("runs").join(&self.run);
        let ledger = runs.join("ledger.jsonl");
        // The commit point (X1): another process never undoes a run.
        if fs::symlink_metadata(&ledger).is_ok() {
            let ours = mode == Mode::InProcess
                && self.genesis_digest.as_ref().is_some_and(|d| {
                    af_install::fsutil::read_regular(&ledger)
                        .ok()
                        .flatten()
                        .is_some_and(|b| af_core::ledger::sha256_hex(&b) == *d)
                });
            if !ours {
                report.committed = true;
                return report;
            }
        }
        let gone = |e: &io::Error| {
            matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            )
        };
        if self.claim {
            match claim::release(leader, &self.run) {
                Ok(true) => report.undone.push("claim".into()),
                Ok(false) => {}
                Err(e) if gone(&e) => {}
                Err(e) => report.left.push(format!("claim: {e}")),
            }
        }
        if self.run_dir {
            match fs::remove_dir_all(&runs) {
                Ok(()) => report
                    .undone
                    .push(format!("run directory {}", runs.display())),
                Err(e) if gone(&e) => {}
                Err(e) => report.left.push(format!("run directory: {e}")),
            }
        }
        if let Some(digest) = &self.spec_digest {
            let spec = ws.join(".agent-flow").join("spec.md");
            // Only the SPEC this start wrote (same bytes), never through a symlink.
            if fs::symlink_metadata(ws.join(".agent-flow")).is_ok_and(|m| m.is_dir())
                && let Ok(Some(bytes)) = af_install::fsutil::read_regular(&spec)
                && af_core::ledger::sha256_hex(&bytes) == *digest
            {
                match fs::remove_file(&spec) {
                    Ok(()) => report.undone.push(format!("{}", spec.display())),
                    Err(e) => report.left.push(format!("spec: {e}")),
                }
            }
        }
        if self.agent_flow_dir {
            let _ = fs::remove_dir(ws.join(".agent-flow"));
        }
        if self.reuse {
            return report;
        }
        let mut keep_branch = false;
        if self.worktree_added {
            match af_boundary::repo::registration(common, ws) {
                Some(reg) if reg.entry != self.ws_name => {
                    keep_branch = true;
                    report.left.push(format!(
                        "{}: registered as another worktree ({}) — kept",
                        ws.display(),
                        reg.entry
                    ));
                }
                Some(_) => {
                    let work = if mode == Mode::InProcess {
                        Ok(false)
                    } else {
                        self.has_work(ctl, ws)
                    };
                    match work {
                        Ok(true) => {
                            keep_branch = true;
                            report.left.push(format!(
                                "{} has work (commits or changes) — kept with its branch {}; remove it \
                                 with `git worktree remove {}` when it is no longer needed",
                                ws.display(),
                                self.branch,
                                ws.display()
                            ));
                        }
                        Err(e) => {
                            keep_branch = true;
                            report.left.push(format!("{}: {e} — kept", ws.display()));
                        }
                        Ok(false) => match ctl
                            .mutate(leader, &["worktree", "remove", "--force", "--", &self.ws])
                        {
                            Ok(_) => report.undone.push(format!("worktree {}", ws.display())),
                            Err(e) => {
                                keep_branch = true;
                                report.left.push(format!(
                                    "{}: git worktree remove: {e} — kept (e.g. `git worktree unlock {}`)",
                                    ws.display(),
                                    ws.display()
                                ));
                            }
                        },
                    }
                }
                None => {
                    if fs::symlink_metadata(ws).is_ok_and(|m| m.is_dir()) {
                        // A checkout directory git did not register (killed mid-add).
                        match fs::remove_dir_all(ws) {
                            Ok(()) => report.undone.push(format!("{}", ws.display())),
                            Err(e) => report.left.push(format!("{}: {e}", ws.display())),
                        }
                    }
                }
            }
        }
        if self.branch_created && !keep_branch {
            match ctl.commit_of(leader, &self.branch) {
                Ok(Some(oid)) if oid == self.base => {
                    match ctl.mutate(leader, &["update-ref", "-d", &self.branch, &self.base]) {
                        Ok(_) => report.undone.push(self.branch.clone()),
                        Err(e) => report.left.push(format!("{}: {e}", self.branch)),
                    }
                }
                Ok(Some(_)) => report.left.push(format!(
                    "{} moved off its base — kept (`git branch -D {}` removes it)",
                    self.branch,
                    self.branch.trim_start_matches("refs/heads/")
                )),
                Ok(None) => {}
                Err(e) => report.left.push(format!("{}: {e}", self.branch)),
            }
        }
        for d in self.dirs.iter().rev() {
            let _ = fs::remove_dir(d);
        }
        report
    }
}

fn remove(common: &Path, run: &str) -> io::Result<()> {
    match fs::remove_file(path(common, run)) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let _ = fs::remove_dir(dir(common));
    Ok(())
}

/// One journal as found: verified, or damaged (with why).
pub enum Found {
    Valid(Box<Journal>),
    Damaged(String),
}

/// Every journal of the repository by run id.
pub fn list(leader: &Path, common: &Path) -> Vec<(String, Found)> {
    let Ok(entries) = fs::read_dir(dir(common)) else {
        return Vec::new();
    };
    let expect = Expect::of(leader, common);
    let mut out: Vec<(String, Found)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let run = name.strip_suffix(".json")?.to_owned();
            crate::runsel::is_uuidv7(&run).then_some(run)
        })
        .map(|run| {
            let found = match af_install::fsutil::read_regular(&path(common, &run)) {
                Ok(Some(bytes)) => match serde_json::from_slice::<Journal>(&bytes) {
                    Ok(j) => match j.validate(&run, &expect) {
                        Ok(()) => Found::Valid(Box::new(j)),
                        Err(why) => Found::Damaged(why),
                    },
                    Err(e) => Found::Damaged(format!("unreadable: {e}")),
                },
                Ok(None) => Found::Damaged("vanished".into()),
                Err(e) => Found::Damaged(format!("unreadable: {e}")),
            };
            (run, found)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// `status.interrupted_starts`: the journals no live `start` holds (the
/// creation lock is free), as `{run, ws, state, reason, recovery}`.
pub fn interrupted(leader: &Path, common: &Path) -> Value {
    let journals = list(leader, common);
    if journals.is_empty() {
        return json!([]);
    }
    let Ok(lock) = fs::File::open(lock_path(common)) else {
        return json!([]);
    };
    if lock.try_lock().is_err() {
        // A start is writing: its journal is live, not interrupted.
        return json!([]);
    }
    let rows: Vec<Value> = journals
        .into_iter()
        .map(|(run, found)| {
            let abort = format!("`af abort --run {run}`");
            match found {
                Found::Valid(j) => {
                    let ledger = common
                        .join("agent-flow")
                        .join("runs")
                        .join(&run)
                        .join("ledger.jsonl");
                    let (state, recovery) = if fs::symlink_metadata(ledger).is_ok() {
                        (
                            "committed",
                            format!(
                                "the run exists — `af continue --run {run}` resumes it; the next `af start` \
                                 or {abort} closes this journal"
                            ),
                        )
                    } else if j.last_error.is_some() {
                        (
                            "stuck",
                            format!("{abort} closes it, undoing what is safe and reporting what it keeps"),
                        )
                    } else {
                        (
                            "pending",
                            format!("the next `af start` undoes it, or {abort}"),
                        )
                    };
                    json!({"run": run, "ws": j.ws, "state": state, "reason": j.last_error,
                           "recovery": recovery})
                }
                Found::Damaged(why) => json!({
                    "run": run, "ws": null, "state": "damaged", "reason": why,
                    "recovery": format!("{abort} closes it (fields that do not verify are never acted on)"),
                }),
            }
        })
        .collect();
    drop(lock);
    json!(rows)
}

/// Undo every interrupted start another process left (called by `start`
/// under the creation lock). Never fails the caller: a journal that keeps
/// something stays as its own run's report item (INV-8).
pub fn recover(ctl: &Ctl, leader: &Path, common: &Path) {
    for (_, found) in list(leader, common) {
        let Found::Valid(mut j) = found else {
            continue; // damaged: reported, never acted on
        };
        let done = j.undo(ctl, leader, common, Mode::Recovery);
        if done.committed || done.left.is_empty() {
            let _ = j.finish(common);
        } else {
            j.last_error = Some(done.left.join("; "));
            let _ = j.save(common);
        }
    }
}

/// `af abort --run <run>` for an interrupted start (under the creation
/// lock): undo what is safe and close the journal. A damaged journal is
/// replaced by the names the run id derives (central ws `int-<run>`, branch
/// `refs/heads/int-<run>` at the base its reflog was created at).
pub fn close(ctl: &Ctl, leader: &Path, common: &Path, run: &str) -> Option<Value> {
    let found = list(leader, common).into_iter().find(|(r, _)| r == run)?.1;
    let (journal, damaged) = match found {
        Found::Valid(j) => (Some(*j), None),
        Found::Damaged(why) => (derived(leader, common, run), Some(why)),
    };
    let done = match &journal {
        Some(j) => j.undo(ctl, leader, common, Mode::Abort),
        None => Undone::default(),
    };
    let closed = remove(common, run);
    let mut body = json!({
        "run": run,
        "action": "start_journal_closed",
        "committed": done.committed,
        "undone": done.undone,
        "left": done.left,
        "damaged": damaged,
        "appended": [],
    });
    if let Err(e) = closed {
        body["error"] = json!(format!("the journal could not be removed: {e}"));
    }
    Some(body)
}

/// The journal a damaged one stands for, from what the run id derives.
fn derived(leader: &Path, common: &Path, run: &str) -> Option<Journal> {
    let expect = Expect::of(leader, common);
    let ws = expect.ws_of(run)?;
    let branch = format!("refs/heads/int-{run}");
    // The base the branch was created at: the first line of its reflog.
    let base = fs::read_to_string(common.join("logs").join(&branch))
        .ok()
        .and_then(|t| {
            t.lines()
                .next()
                .and_then(|l| l.split(' ').nth(1))
                .map(str::to_owned)
        })
        .filter(|b| is_oid(b))
        .unwrap_or_default();
    Some(Journal {
        run: run.to_owned(),
        ws_name: format!("int-{run}"),
        ws: ws.to_string_lossy().into_owned(),
        branch,
        branch_created: !base.is_empty(),
        base,
        reuse: false,
        worktree_added: true,
        run_dir: true,
        claim: true,
        ..Journal::default()
    })
}

/// Whether `run` has a start journal.
pub fn exists(common: &Path, run: &str) -> bool {
    fs::symlink_metadata(path(common, run)).is_ok()
}
