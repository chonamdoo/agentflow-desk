//! The start journal `<common>/agent-flow/starts/<run>.json` (design §6·§14.1
//! v2.10.10·v2.10.11 incl. the third-review amendment).
//!
//! `start` writes its journal under the workspace-creation lock before any
//! external effect and records each effect's *intent* before taking it (the
//! branch, the checkout, the central dirs, the adopted checkout's
//! `.agent-flow/`, the SPEC digest *after* its `O_EXCL` create, the run
//! directory, the genesis digest, the claim).
//!
//! - **Commit point**: the durable genesis ledger. After it the run exists
//!   (INV-6): its own `continue`/`abort` close the journal under the run lock.
//! - **Who undoes**: only (i) the failing `start` itself, holding the run lock
//!   from the genesis check through the run directory removal, and (ii)
//!   `af abort --run <id>`, under the creation lock and the run's lock.
//!   Every other process only *reports* a journal (`status.interrupted_starts`)
//!   — no cross-process undo.
//! - **Validation**: every field against what the run id, the state root and
//!   the repo id derive; a reused checkout another run owns is `damaged`. A
//!   journal that does not verify is never acted on.
//! - **What `abort` deletes**: only what the run provably created — the
//!   `int-<run>` branch while at its base, its own central ws while unchanged
//!   beyond the files it carried and its own SPEC, a run directory without a
//!   ledger. Nothing inside a reused checkout; an observation failure keeps.
//!   What is kept is reported with the exact command.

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reuse_checkout: Option<crate::control::StartCheckout>,
    #[serde(default)]
    pub dirs: Vec<String>,
    #[serde(default)]
    pub branch_created: bool,
    #[serde(default)]
    pub worktree_added: bool,
    #[serde(default)]
    pub carried: Vec<String>,
    /// `sha256` of each carried file as copied (최종 리뷰 개정: a carried
    /// file is start's own only while its bytes are these).
    #[serde(default)]
    pub carried_digests: std::collections::BTreeMap<String, String>,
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
    /// The failing `start` itself, holding the run lock.
    InProcess,
    /// `af abort --run <id>`, holding the creation lock and the run lock.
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
        Self::with_state(leader, common, state)
    }

    pub fn with_state(leader: &Path, common: &Path, state: Option<PathBuf>) -> Expect {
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

/// Infer the starter's `state_root` from a journal's recorded `ws` path when it matches
/// `<state_root>/worktrees/<repo_id>/int-<run>` (so cross-state-root rollback/sweep still
/// validates and undoes the starter's worktree rather than the caller's state root, #83 #11).
fn infer_starter_state_root(ws: &str, common: &Path, run: &str) -> Option<PathBuf> {
    let repo = af_install::repoid::read(common).ok()?;
    let ws_path = Path::new(ws);
    if !ws_path.is_absolute() {
        return None;
    }
    if ws_path.file_name()?.to_str()? != format!("int-{run}") {
        return None;
    }
    let repo_dir = ws_path.parent()?;
    if repo_dir.file_name()?.to_str()? != repo {
        return None;
    }
    let worktrees_dir = repo_dir.parent()?;
    if worktrees_dir.file_name()?.to_str()? != "worktrees" {
        return None;
    }
    let state_dir = worktrees_dir.parent()?;
    if state_dir.as_os_str().is_empty() {
        return None;
    }
    Some(state_dir.to_path_buf())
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
            let path = Path::new(&self.ws);
            if let Some(checkout) = &self.reuse_checkout {
                if checkout.path != path || !path.is_absolute() {
                    return Err("journal checkout does not match ws".into());
                }
                if crate::start::verify_reuse_checkout(&expect.common, path, checkout).is_none() {
                    return Ok(());
                }
            }
            let ws = canonical(path);
            let registered = af_boundary::repo::checkouts(&expect.leader, &expect.common);
            if ws == canonical(&expect.leader) || !registered.contains(&ws) {
                return Err("ws is not a linked checkout of this repository".into());
            }
            let views = crate::runsel::all(&expect.leader, &expect.common);
            if let Some(owner) = crate::runsel::owner_of_checkout(&views, &ws)
                && owner.run != run
            {
                return Err(format!(
                    "ws is the integration workspace of run {}",
                    owner.run
                ));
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
            .chain(self.carried_digests.keys())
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

    /// Whether the orphan ws holds anything that is not provably start's own
    /// (최종 리뷰 개정, F1): `None` when it is clean — HEAD at its base, and
    /// `git status --ignored --untracked-files=all` shows only carried files
    /// whose bytes are the digests journaled at copy time and its own SPEC;
    /// `Some(commits)` otherwise (`commits`: HEAD moved off the base).
    fn user_data(&self, ctl: &Ctl, ws: &Path) -> Result<Option<bool>, String> {
        let head = ctl.commit_of(ws, "HEAD").map_err(|e| format!("git: {e}"))?;
        if head.as_deref() != Some(self.base.as_str()) {
            return Ok(Some(true));
        }
        let out = ctl
            .observe(
                ws,
                &[
                    "status",
                    "--porcelain=v1",
                    "-z",
                    "--ignored=matching",
                    "--untracked-files=all",
                ],
            )
            .map_err(|e| format!("git status: {e}"))?;
        let same = |rel: &str, digest: &str| {
            af_install::fsutil::read_regular(&ws.join(rel))
                .ok()
                .flatten()
                .is_some_and(|b| af_core::ledger::sha256_hex(&b) == digest)
        };
        let own_spec = self
            .spec_digest
            .as_ref()
            .is_some_and(|d| same(".agent-flow/spec.md", d));
        let mut entries = out.split(|b| *b == 0).filter(|e| !e.is_empty());
        while let Some(entry) = entries.next() {
            let text = String::from_utf8_lossy(entry);
            let (code, rel) = text.split_at(text.len().min(3));
            if code.starts_with('R') || code.starts_with('C') {
                entries.next(); // the rename source
            }
            let new_file = code == "?? " || code == "!! ";
            let replaced = code == " M " && !self.reuse;
            let ours = (new_file && self.carried_digests.get(rel).is_some_and(|d| same(rel, d)))
                || ((new_file || replaced) && own_spec && rel == ".agent-flow/spec.md");
            if !ours {
                return Ok(Some(false));
            }
        }
        Ok(None)
    }

    /// Undo what the journal names (newest first). The caller holds the
    /// run's lock (and, for `Abort`, the creation lock).
    pub fn undo(&self, ctl: &Ctl, leader: &Path, common: &Path, mode: Mode) -> Undone {
        self.undo_with_deadline(ctl, leader, common, mode, None)
    }

    pub(crate) fn undo_with_deadline(
        &self,
        ctl: &Ctl,
        leader: &Path,
        common: &Path,
        mode: Mode,
        deadline: Option<std::time::Instant>,
    ) -> Undone {
        let _gd = deadline.map(crate::gitctl::DeadlineGuard::enter);
        let mut report = Undone::default();
        let ws = Path::new(&self.ws);
        let runs = common.join("agent-flow").join("runs").join(&self.run);
        let ledger = runs.join("ledger.jsonl");
        // The commit point: a run with a ledger is never undone from a
        // journal — except by the failing start itself while the ledger is
        // still its genesis bytes (nobody else could have used it: the run
        // lock has been held throughout).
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
        if self.reuse {
            if let Some(digest) = self.spec_digest.as_deref() {
                let spec = ws.join(".agent-flow/spec.md");
                match self.cleanup_reused_spec(ws, common, digest, mode) {
                    Ok(Some(_)) if mode == Mode::InProcess => {
                        report.undone.push(spec.display().to_string());
                    }
                    Ok(Some(to)) => report.undone.push(format!(
                        "{} moved aside to {} (this start's SPEC; the checkout takes a new `--spec`)",
                        spec.display(),
                        to.display()
                    )),
                    Ok(None) => {}
                    Err(e) => report.left.push(format!("{}: {e} — kept", spec.display())),
                }
            }
            return report;
        }
        let remove_cmd = format!("`git worktree remove --force {}`", ws.display());
        let mut keep_branch = false;
        if self.worktree_added {
            if deadline.is_some_and(|dl| std::time::Instant::now() >= dl) {
                report
                    .left
                    .push(format!("{}: budget deadline exceeded — kept", ws.display()));
                if self.branch_created {
                    report
                        .left
                        .push(format!("{}: budget deadline exceeded — kept", self.branch));
                }
                return report;
            }
            let entry = common.join("worktrees").join(&self.ws_name);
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
                        Ok(None)
                    } else {
                        self.user_data(ctl, ws)
                    };
                    match work {
                        Ok(Some(commits)) => {
                            // User data: the whole directory is moved aside and
                            // only its registration pruned — nothing deleted.
                            keep_branch = commits;
                            match quarantine_dir(ws, &self.run) {
                                Ok(to) => {
                                    let _ = ctl.mutate(leader, &["worktree", "prune"]);
                                    report.undone.push(format!(
                                        "{} holds data this start did not make — moved aside to {} \
                                         (its worktree registration pruned){}",
                                        ws.display(),
                                        to.display(),
                                        if commits {
                                            format!("; its commits stay on {}", self.branch)
                                        } else {
                                            String::new()
                                        }
                                    ));
                                }
                                Err(e) => {
                                    keep_branch = true;
                                    report.left.push(format!("{}: {e} — kept", ws.display()));
                                }
                            }
                        }
                        Err(e) => {
                            keep_branch = true;
                            report.left.push(format!(
                                "{}: {e} — kept; {remove_cmd} removes it",
                                ws.display()
                            ));
                        }
                        Ok(None) => match ctl
                            .mutate(leader, &["worktree", "remove", "--force", "--", &self.ws])
                        {
                            Ok(_) => report.undone.push(format!("worktree {}", ws.display())),
                            Err(e) => {
                                keep_branch = true;
                                report.left.push(format!(
                                    "{}: git worktree remove: {e} — kept (`git worktree unlock {}`, then \
                                     {remove_cmd})",
                                    ws.display(),
                                    ws.display()
                                ));
                            }
                        },
                    }
                }
                None if fs::symlink_metadata(&entry).is_ok() => {
                    // git has an entry but the checkout does not verify:
                    // an observation failure keeps (Codex 3).
                    keep_branch = true;
                    report.left.push(format!(
                        "{}: its registration does not verify — kept; {remove_cmd} removes it",
                        ws.display()
                    ));
                }
                None => match fs::symlink_metadata(ws) {
                    Err(_) => {}
                    Ok(_) if mode == Mode::InProcess => match fs::remove_dir_all(ws) {
                        // A checkout directory this process's git did not register.
                        Ok(()) => report.undone.push(ws.display().to_string()),
                        Err(e) => report.left.push(format!("{}: {e}", ws.display())),
                    },
                    Ok(_) => {
                        if fs::remove_dir(ws).is_ok() {
                            report.undone.push(ws.display().to_string());
                        } else {
                            // Not registered, not empty: moved aside inside the
                            // central root (격리 개정), never deleted.
                            match quarantine_dir(ws, &self.run) {
                                Ok(to) => report.undone.push(format!(
                                    "{} (not a registered checkout) moved aside to {}",
                                    ws.display(),
                                    to.display()
                                )),
                                Err(e) => {
                                    keep_branch = true;
                                    report.left.push(format!("{}: {e} — kept", ws.display()));
                                }
                            }
                        }
                    }
                },
            }
        }
        if self.branch_created && !keep_branch {
            if deadline.is_some_and(|dl| std::time::Instant::now() >= dl) {
                report
                    .left
                    .push(format!("{}: budget deadline exceeded — kept", self.branch));
                return report;
            }
            match ctl.commit_of(leader, &self.branch) {
                Ok(Some(oid)) if oid == self.base => {
                    match ctl.mutate(leader, &["update-ref", "-d", &self.branch, &self.base]) {
                        Ok(_) => report.undone.push(self.branch.clone()),
                        Err(e) => report.left.push(format!("{}: {e}", self.branch)),
                    }
                }
                Ok(Some(_)) => report.left.push(format!(
                    "{} moved off its base — kept; `git branch -D {}` removes it",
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

    fn cleanup_reused_spec(
        &self,
        ws: &Path,
        common: &Path,
        digest: &str,
        mode: Mode,
    ) -> io::Result<Option<PathBuf>> {
        use rustix::fs::{
            AtFlags, FileType, Mode as FileMode, OFlags, RenameFlags, fstat, open, openat,
            renameat_with, unlinkat,
        };
        use std::io::Read as _;

        let dir_flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::RDONLY;
        let root = match open(ws, dir_flags, FileMode::empty()) {
            Ok(root) => root,
            Err(_) if self.reuse_checkout.is_some() => {
                return Err(io::Error::other("reuse_checkout_unverified"));
            }
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if self.reuse_checkout.as_ref().is_some_and(|checkout| {
            !crate::start::reuse_checkout_matches_open_dir(common, ws, checkout, &root)
        }) {
            return Err(io::Error::other("reuse_checkout_unverified"));
        }
        let agent_flow = match openat(&root, ".agent-flow", dir_flags, FileMode::empty()) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        let fd = match openat(
            &agent_flow,
            "spec.md",
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK,
            FileMode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !FileType::from_raw_mode(fstat(&fd)?.st_mode).is_file() {
            return Err(io::Error::other("SPEC is not a regular file"));
        }
        let mut bytes = Vec::new();
        fs::File::from(fd).read_to_end(&mut bytes)?;
        if af_core::ledger::sha256_hex(&bytes) != digest {
            return Err(io::Error::other(
                "changed after this start wrote it; use another checkout or start it without `--spec`",
            ));
        }
        if mode == Mode::InProcess {
            unlinkat(&agent_flow, "spec.md", AtFlags::empty())?;
            if self.agent_flow_dir {
                let _ = unlinkat(&root, ".agent-flow", AtFlags::REMOVEDIR);
            }
            return Ok(Some(ws.join(".agent-flow/spec.md")));
        }
        let name = format!("spec.aborted-{}.md", self.run);
        renameat_with(
            &agent_flow,
            "spec.md",
            &agent_flow,
            name.as_str(),
            RenameFlags::NOREPLACE,
        )?;
        Ok(Some(ws.join(".agent-flow").join(name)))
    }
}

/// Move an unregistered central ws directory to `<central>/.aborted/<run>-<n>/`.
fn quarantine_dir(ws: &Path, run: &str) -> io::Result<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let central = ws
        .parent()
        .ok_or_else(|| io::Error::other("the workspace has no parent"))?;
    let aside = central.join(".aborted");
    match fs::create_dir(&aside) {
        Ok(()) => fs::set_permissions(&aside, fs::Permissions::from_mode(0o700))?,
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(e),
    }
    if !fs::symlink_metadata(&aside)?.is_dir() {
        return Err(io::Error::other(format!(
            "{} is not a directory",
            aside.display()
        )));
    }
    for n in 1..1000 {
        let to = aside.join(format!("{run}-{n}"));
        match rustix::fs::renameat_with(
            rustix::fs::CWD,
            ws,
            rustix::fs::CWD,
            &to,
            rustix::fs::RenameFlags::NOREPLACE,
        ) {
            Ok(()) => return Ok(to),
            Err(rustix::io::Errno::EXIST) | Err(rustix::io::Errno::NOTEMPTY) => continue,
            Err(e) => return Err(e.into()),
        }
    }
    Err(io::Error::other("no free quarantine name"))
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
    af_core::sort::by(&mut out, &mut |a, b| a.0.cmp(&b.0));
    out
}

/// `status.interrupted_starts`: the journals no live `start` holds (the
/// creation lock is free), as `{run, ws, state, reason, recovery}`. Report
/// only: nothing here or in any other run's verb acts on them.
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
                                "the run exists — `af continue --run {run}` resumes it (and closes this \
                                 journal), {abort} ends it"
                            ),
                        )
                    } else {
                        (
                            "pending",
                            format!(
                                "{abort} undoes what this start provably created and reports the rest"
                            ),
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

/// `af abort --run <run>` for an interrupted start (the caller holds the
/// creation lock; the run's lock is taken here when its directory exists):
/// undo what the run provably created and close the journal. A damaged
/// journal is replaced by the names the run id derives (central ws
/// `int-<run>`, branch `refs/heads/int-<run>` at the base its reflog was
/// created at).
/// Close a pre-genesis start journal bounded by `deadline`, mapping lock timeout to exit `3` (`busy`).
pub fn close_until(
    ctl: &Ctl,
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: std::time::Instant,
) -> Result<Value, (String, u8)> {
    let found = list(leader, common).into_iter().find(|(r, _)| r == run);
    let (journal, damaged) = match found {
        Some((_, Found::Valid(j))) => (Some(*j), None),
        Some((_, Found::Damaged(why))) => (derived(leader, common, run), Some(why)),
        None => (None, None),
    };
    // The run's lock (§6 3차 리뷰): a run directory without a ledger is
    // removed only under it.
    let run_lock = match crate::store::RunDir::open(common, run) {
        Ok(dir) => {
            let rem = deadline.saturating_duration_since(std::time::Instant::now());
            if rem.is_zero() {
                return Err((format!("busy: timed out waiting for run {run} lock"), 3));
            }
            let max_wait = rem.min(crate::seams::lock_deadline(std::time::Duration::from_secs(
                60,
            )));
            Some(
                dir.lock_timeout_with_stale_or_frozen(max_wait)
                    .map_err(|e| {
                        if e.kind() == io::ErrorKind::TimedOut {
                            (format!("busy: {e}"), 3)
                        } else {
                            (format!("run lock: {e}"), 1)
                        }
                    })?,
            )
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err((format!("cannot open run {run}: {e}"), 1)),
    };
    let mut done = match &journal {
        Some(j) => j.undo_with_deadline(ctl, leader, common, Mode::Abort, Some(deadline)),
        None => Undone::default(),
    };
    drop(run_lock);
    let timed_out = std::time::Instant::now() >= deadline && !done.committed;
    let should_remove = done.committed || (done.left.is_empty() && !timed_out);
    let closed = if should_remove {
        remove(common, run)
    } else {
        if timed_out && done.left.is_empty() {
            done.left
                .push("budget deadline exceeded before journal removal".to_owned());
        }
        Ok(())
    };
    let action = if should_remove && closed.is_ok() {
        "start_journal_closed"
    } else {
        "start_journal_kept"
    };
    let mut body = json!({
        "run": run,
        "action": action,
        "committed": done.committed,
        "undone": done.undone,
        "left": done.left,
        "damaged": damaged,
        "appended": [],
    });
    if !should_remove && timed_out {
        body["error"] =
            json!("the journal was kept on disk because cleanup did not finish within budget");
    } else if !should_remove {
        body["error"] = json!("the journal was kept on disk because rollback left work incomplete");
    } else if let Err(e) = closed {
        body["error"] = json!(format!("the journal could not be removed: {e}"));
    }
    Ok(body)
}

/// Roll back a start journal under caller-held `worktree-create.lock` (CONTRACTS.md
/// §3.4 step 6, §3.5 step 3) within `deadline`. Unlike [`close`], if `undo` leaves any
/// entries in `left`, the journal is kept open on disk with `last_error` updated so later
/// sweep/abort sees it.
pub fn rollback_request(
    ctl: &Ctl,
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: std::time::Instant,
) -> Result<Undone, String> {
    rollback_request_with_policy(ctl, leader, common, run, deadline, false)
}

/// Variant of [`rollback_request`] supporting optional §6.5(a)(b) bounded `run.lock` eviction (#190 m9).
pub fn rollback_request_with_policy(
    ctl: &Ctl,
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: std::time::Instant,
    evict_run_lock: bool,
) -> Result<Undone, String> {
    rollback_request_inner(ctl, leader, common, run, deadline, evict_run_lock, false)
}

pub(crate) fn rollback_verified_request(
    ctl: &Ctl,
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: std::time::Instant,
) -> Result<Undone, String> {
    rollback_request_inner(ctl, leader, common, run, deadline, false, true)
}

fn rollback_request_inner(
    ctl: &Ctl,
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: std::time::Instant,
    evict_run_lock: bool,
    require_verified_journal: bool,
) -> Result<Undone, String> {
    let has_journal = exists_checked(common, run)
        .map_err(|e| format!("cannot stat start journal for {run}: {e}"))?;
    let journal = if has_journal {
        let jpath = path(common, run);
        let verified = af_install::fsutil::read_regular(&jpath)
            .ok()
            .flatten()
            .and_then(|bytes| serde_json::from_slice::<Journal>(&bytes).ok())
            .filter(|j| {
                j.validate(run, &Expect::of(leader, common)).is_ok()
                    || infer_starter_state_root(&j.ws, common, run).is_some_and(|state| {
                        j.validate(run, &Expect::with_state(leader, common, Some(state)))
                            .is_ok()
                    })
            });
        if require_verified_journal && verified.is_none() {
            return Err(format!("cannot verify start journal for {run}"));
        }
        verified.or_else(|| derived(leader, common, run))
    } else {
        None
    };
    let remaining = deadline.saturating_duration_since(std::time::Instant::now());
    let run_lock = match crate::store::RunDir::open(common, run) {
        Ok(dir) => {
            let lock = if evict_run_lock {
                let wait = remaining.min(std::time::Duration::from_secs(5));
                dir.lock_timeout_with_policy(wait, deadline, true)
                    .map_err(|e| format!("run lock: {e}"))?
            } else {
                dir.lock_timeout(remaining)
                    .map_err(|e| format!("run lock: {e}"))?
            };
            Some(lock)
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(format!("cannot open run {run}: {e}")),
    };
    let _git_deadline = crate::gitctl::DeadlineGuard::enter(deadline);
    let done = match &journal {
        Some(j) if require_verified_journal => {
            j.undo_with_deadline(ctl, leader, common, Mode::Abort, Some(deadline))
        }
        Some(j) => j.undo(ctl, leader, common, Mode::Abort),
        None => Undone::default(),
    };
    drop(run_lock);
    if done.committed || done.left.is_empty() {
        remove(common, run).map_err(|e| format!("cannot remove start journal: {e}"))?;
    } else if let Some(mut j) = journal {
        j.last_error = Some(done.left.join("; "));
        let _ = j.save(common);
    }
    Ok(done)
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

/// Whether `run` has a start journal (fail-closed `Err` on non-ENOENT stat errors).
pub fn exists_checked(common: &Path, run: &str) -> io::Result<bool> {
    match fs::symlink_metadata(path(common, run)) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// Whether `run` has a start journal.
pub fn exists(common: &Path, run: &str) -> bool {
    exists_checked(common, run).unwrap_or(false)
}

/// Close the journal of a committed run (its ledger exists; the caller holds
/// the run lock): nothing is undone.
pub fn close_committed(common: &Path, run: &str) -> io::Result<()> {
    remove(common, run)
}

pub(crate) fn close_committed_until(
    common: &Path,
    run: &str,
    deadline: std::time::Instant,
) -> io::Result<()> {
    use rustix::fs::{AtFlags, Mode, OFlags, fstat, open, openat, statat, unlinkat};

    if !crate::runsel::is_uuidv7(run) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid run id",
        ));
    }
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let root = open(common.join("agent-flow"), flags, Mode::empty())?;
    let starts = match openat(&root, "starts", flags, Mode::empty()) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(e.into()),
    };
    let name = format!("{run}.json");
    crate::store::check_cleanup_deadline(Some(deadline))?;
    match unlinkat(&starts, &name, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    }
    if let Ok(held) = fstat(&starts)
        && statat(&root, "starts", AtFlags::SYMLINK_NOFOLLOW)
            .is_ok_and(|st| (st.st_dev, st.st_ino) == (held.st_dev, held.st_ino))
        && crate::store::check_cleanup_deadline(Some(deadline)).is_ok()
    {
        let _ = unlinkat(&root, "starts", AtFlags::REMOVEDIR);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn close_until_preserves_journal_when_budget_deadline_expired() {
        let root = std::env::temp_dir().join(format!("af-journal-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let leader = root.join("leader");
        let common = root.join("common");
        fs::create_dir_all(&leader).unwrap();
        fs::create_dir_all(dir(&common)).unwrap();
        let run = "0192f3a4-5b6c-7000-8000-000000000006";
        let j = Journal {
            run: run.to_owned(),
            branch: format!("refs/heads/int-{run}"),
            branch_created: true,
            base: "deadbeef".repeat(5),
            ws: root.join("ws").display().to_string(),
            ws_name: format!("int-{run}"),
            worktree_added: true,
            ..Journal::default()
        };
        fs::write(path(&common, run), serde_json::to_vec(&j).unwrap()).unwrap();
        let ctl = Ctl {
            path: PathBuf::from("/usr/bin/git"),
            gitconfig: root.join("none"),
        };
        let expired = std::time::Instant::now() - std::time::Duration::from_secs(1);
        let body = close_until(&ctl, &leader, &common, run, expired).unwrap();
        assert!(
            path(&common, run).is_file(),
            "journal MUST stay on disk on expired deadline: {body}"
        );
        assert_eq!(
            body["action"].as_str(),
            Some("start_journal_kept"),
            "{body}"
        );
        assert!(!body["left"].as_array().unwrap().is_empty(), "{body}");
        assert!(
            body["error"].as_str().unwrap().contains("within budget"),
            "{body}"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
