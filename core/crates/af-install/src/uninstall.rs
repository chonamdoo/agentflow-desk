//! `af uninstall [--root <dir>] [--purge-state [--apply]]` — packaging r1
//! §5.4, design §32.x `feat/1b-uninstall-v1` (the order is the contract).
//!
//! arguments → target (linked worktree refused) → install lease +
//! `worktree-create.lock` → durable active-run judgement (any active run:
//! nothing is written) → records (damage and an unfinished install refuse;
//! an unfinished uninstall resumes its generation) → plan (every
//! disposition decided before the first write) → writes, journaled like an
//! install (`kind: "uninstall"`): host registration → entry link → launcher
//! links → editable assets (byte-exact backup first) → skill index → stale
//! claims → exclude block → gitconfig → installed binary and `kit/` →
//! receipt → kit.json → journal. `--purge-state` alone is a dry run of the
//! whole command; with `--apply` the ended runs whose workspaces are gone
//! are sealed into the state root archive and removed from the runtime root.
//!
//! Nothing judged here needs the records to stay: every disposition is read
//! from the bytes on disk again, so a crash anywhere converges on the next
//! `af uninstall` (or is undone by `af install`, which resumes the same
//! generation as an install).

use std::collections::BTreeSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use af_core::record::Payload;
use rustix::fs::{FlockOperation, OFlags, flock};
use serde_json::{Value, json};

use crate::fsutil::{CHANGED, Root};
use crate::install::{
    BINARY, EXCLUDE, GITCONFIG, GITCONFIG_PATH, JOURNAL, KIT, KIT_JSON, RECEIPT, RECOVER, TREES,
    Writer, backup_path, git_tracks, in_trees, json_file,
};
use crate::kitjson::{Installed, KitRecord, Layout};
use crate::records::{Journal, Receipt};
use crate::{
    active, claude, exclude, extension, fsutil, install, kitjson, repoid, skill_export, skills,
    state_root, target, txn, v1,
};

pub const USAGE: &str = "\
usage: af uninstall [--root <dir>] [--purge-state [--apply]]

Removes what `af install` wrote into the git checkout <dir> (default: the
checkout of the working directory): the installed binary and kit records,
the .agent-flow/bin links, the managed host hooks, the entry skill link, the
host skill copies `af skill apply` made (still holding their recorded bytes),
the exclude blocks, the controller gitconfig and the kit assets that still hold
the recorded bytes (each after a byte-exact copy under
.agent-flow/backups/<generation>/). User edits, git-tracked and unrecorded
files, team.yaml, backups (`af skill apply`'s journal and skill-backups
too), the install lock and the run ledgers stay.
Nothing is written while a run is active.
--purge-state also removes the runtime state of ended runs whose workspaces
are gone (their ledgers are sealed into the state root archive first); without
--apply it only reports what the whole command would do and writes nothing.
";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Options {
    pub root: Option<String>,
    pub purge: bool,
    pub apply: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Parsed {
    Help,
    Run(Options),
}

/// Parse `uninstall` arguments; `--help`/`-h` anywhere wins (#187).
pub fn parse(args: &[String]) -> Result<Parsed, String> {
    if args.iter().any(|a| a == "--help" || a == "-h") {
        return Ok(Parsed::Help);
    }
    let mut opts = Options::default();
    let mut iter = args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) if f.starts_with("--") => (f, Some(v)),
            _ => (arg.as_str(), None),
        };
        match flag {
            "--root" => {
                if opts.root.is_some() {
                    return Err("--root given twice".to_owned());
                }
                let value = match inline {
                    Some(v) => Some(v.to_owned()),
                    None => iter.next().cloned(),
                };
                match value {
                    Some(v) if !v.is_empty() && !v.starts_with('-') => opts.root = Some(v),
                    _ => return Err("--root requires a value".to_owned()),
                }
            }
            "--purge-state" if inline.is_none() => opts.purge = true,
            "--apply" if inline.is_none() => opts.apply = true,
            _ => return Err(format!("unknown argument: {arg}")),
        }
    }
    if opts.apply && !opts.purge {
        return Err("--apply goes with --purge-state only".to_owned());
    }
    Ok(Parsed::Run(opts))
}

/// stdout, stderr and the exit code of one uninstall.
#[derive(Debug, Default)]
pub struct Outcome {
    pub stdout: String,
    pub stderr: String,
    pub code: u8,
}

impl Outcome {
    fn refuse(mut self, message: impl AsRef<str>) -> Outcome {
        self.stderr
            .push_str(&format!("af uninstall: {}\n", message.as_ref()));
        self.code = 2;
        self
    }
    fn fail(mut self, message: impl AsRef<str>) -> Outcome {
        self.stderr
            .push_str(&format!("af uninstall: {}\n", message.as_ref()));
        self.code = 1;
        self
    }
    fn say(&mut self, line: impl AsRef<str>) {
        self.stdout.push_str(line.as_ref());
        self.stdout.push('\n');
    }
}

/// One planned step (decided before the first write).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Action {
    /// A host registration file (`.claude/settings.local.json`,
    /// `.codex/hooks.json`) without its managed hooks (`None`: the file held
    /// nothing else and goes).
    Settings {
        file: &'static str,
        planned: String,
        original: Vec<u8>,
        new: Option<Vec<u8>>,
    },
    /// A symlink of ours (`rel` → `target`), re-checked before the unlink.
    Unlink { rel: String, target: PathBuf },
    /// A regular file holding `digest`; `backup` = the copy's slot, written
    /// first; `why` = the note on the backup line.
    Remove {
        rel: String,
        digest: String,
        backup: Option<String>,
        why: Option<&'static str>,
    },
    /// A file of ours whose bytes do not matter (a probe leftover, a record).
    Delete { rel: String, quiet: bool },
    /// The stale claim of an ended run.
    Claim { run: String },
    /// `<common>/info/exclude` without the kit block.
    Exclude { planned: String, new: Vec<u8> },
    /// A directory, removed when empty.
    Rmdir(String),
    /// A report line only.
    Kept(String),
}

impl Action {
    fn mutates(&self) -> bool {
        !matches!(self, Action::Rmdir(_) | Action::Kept(_))
    }

    /// The dry-run line (`None`: silent).
    fn would(&self) -> Option<String> {
        Some(match self {
            Action::Settings {
                file, new: Some(_), ..
            } => format!("would remove agent-flow hooks from {file} (a byte-exact copy first)"),
            Action::Settings {
                file, new: None, ..
            } => {
                format!("would remove: {file} (only agent-flow hooks; a byte-exact copy first)")
            }
            Action::Unlink { rel, .. } => format!("would remove: {rel}"),
            Action::Remove {
                rel, backup: None, ..
            } => format!("would remove: {rel}"),
            Action::Remove { rel, .. } => format!("would remove: {rel} (a byte-exact copy first)"),
            Action::Delete { quiet: true, .. } | Action::Rmdir(_) => return None,
            Action::Delete { rel, .. } => format!("would remove: {rel}"),
            Action::Claim { run } => format!(
                "would remove stale claim: .agent-flow/runs/{run}/active (the run has ended)"
            ),
            Action::Exclude { .. } => {
                "would remove the agent-flow block from .git/info/exclude".to_owned()
            }
            Action::Kept(line) => line.clone(),
        })
    }
}

/// A purge decision for one run (or the remains of an interrupted purge).
#[derive(Clone, Debug, PartialEq, Eq)]
enum Purge {
    Run {
        run: String,
        digest: String,
        archive: PathBuf,
    },
    Finish(String),
    Kept(String),
}

/// Whether the regular file `rel` (holding `bytes`) can be removed as kit
/// bytes: untracked by git and with a safe backup location.
fn owned(rel: &str, digest: String, generation: u64, git: Option<&str>, leader: &Path) -> Action {
    let backup = backup_path(generation, rel);
    if fsutil::unsafe_component(leader, Path::new(&backup)).is_some() {
        return Action::Kept(format!("kept (the backup location is a symlink): {rel}"));
    }
    match git_tracks(git, leader, rel) {
        Some(false) => Action::Remove {
            rel: rel.to_owned(),
            digest,
            backup: Some(backup),
            why: None,
        },
        Some(true) => Action::Kept(format!("kept (tracked by git): {rel}")),
        None => Action::Kept(format!("kept (git could not answer): {rel}")),
    }
}

/// The directories below `tree` that hold `rel`, deepest first.
fn parents_in_tree(rel: &str) -> Vec<String> {
    let Some(tree) = TREES.iter().find(|t| rel.starts_with(*t)) else {
        return Vec::new();
    };
    let tree = tree.trim_end_matches('/');
    let mut out = Vec::new();
    let mut dir = Path::new(rel).parent();
    while let Some(d) = dir.filter(|d| d.as_os_str() != tree && d.starts_with(tree)) {
        out.push(d.to_string_lossy().into_owned());
        dir = d.parent();
    }
    out
}

/// A symlink at `rel` whose target is exactly one of `targets`.
fn link_to(leader: &Path, rel: &str, targets: &[PathBuf]) -> Option<Result<PathBuf, ()>> {
    let path = leader.join(rel);
    let meta = std::fs::symlink_metadata(&path).ok()?;
    if !meta.file_type().is_symlink() {
        return Some(Err(()));
    }
    match std::fs::read_link(&path) {
        Ok(t) if targets.contains(&t) => Some(Ok(t)),
        _ => Some(Err(())),
    }
}

/// The `ws.allocated` paths a ledger records.
fn ws_paths(bytes: &[u8], run: &str) -> Vec<String> {
    af_core::read(bytes, run)
        .ledger
        .records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::WsAllocated(ws) => Some(ws.path.clone()),
            _ => None,
        })
        .collect()
}

/// Whether git still registers a checkout at `ws` (`<common>/worktrees/*/gitdir`).
fn registered(common: &Path, ws: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(common.join("worktrees")) else {
        return false;
    };
    let real = std::fs::canonicalize(ws).ok();
    entries.flatten().any(|entry| {
        let Ok(Some(bytes)) = fsutil::read_regular(&entry.path().join("gitdir")) else {
            return false;
        };
        let text = String::from_utf8_lossy(&bytes);
        let gitdir = Path::new(text.trim_end());
        let checkout = gitdir.parent().unwrap_or(gitdir);
        checkout == ws || real.as_deref() == Some(checkout)
    })
}

/// The seal of a purged run's ledger (`seal.json.files`).
fn seal_files(ledger: &[u8]) -> Value {
    json!([{"path": "ledger.jsonl", "sha256": fsutil::sha256_hex(ledger), "bytes": ledger.len()}])
}

/// Whether the archive `dir` already holds the seal of exactly these files.
fn sealed_as(dir: &Path, files: &Value) -> Option<bool> {
    if std::fs::symlink_metadata(dir).is_err() {
        return None;
    }
    let seal = fsutil::read_regular(&dir.join("seal.json"))
        .ok()
        .flatten()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    Some(seal.is_some_and(|s| &s["files"] == files))
}

/// Seal `ledger` as `<parent>/<run>/` (temporary directory + fsync + rename);
/// an archive already there is reused only when it seals the same files.
fn seal(parent: &Path, run: &str, ledger: &[u8]) -> io::Result<()> {
    let files = seal_files(ledger);
    let dir = parent.join(run);
    match sealed_as(&dir, &files) {
        Some(true) => return Ok(()),
        Some(false) => {
            return Err(io::Error::other(format!(
                "{} exists with other contents — not overwritten",
                dir.display()
            )));
        }
        None => {}
    }
    std::fs::create_dir_all(parent)?;
    for d in [parent.parent().unwrap_or(parent), parent] {
        let m = std::fs::symlink_metadata(d)?;
        if m.file_type().is_symlink() || !m.is_dir() {
            return Err(io::Error::other(format!(
                "{} is a symlink or not a directory",
                d.display()
            )));
        }
    }
    let root = Root::open(parent)?;
    let tmp = format!(".{run}.purge-tmp");
    root.remove_tree(Path::new(&tmp))?;
    root.ensure_dir(Path::new(&tmp), 0o700)?;
    root.write(&Path::new(&tmp).join("ledger.jsonl"), ledger, 0o600)?;
    let body = json!({"run": run, "kind": "purged", "files": files, "ts": fsutil::now_rfc3339()});
    root.write(
        &Path::new(&tmp).join("seal.json"),
        &fsutil::json_bytes(&body),
        0o600,
    )?;
    root.rename(Path::new(&tmp), Path::new(run))
}

/// Plan the removal of the managed hooks (argv0 = an installed binary,
/// argv1 = `hook`) from the host hooks file `file`: custom entries and other
/// keys stay (#42), the original is backed up first. `Err` refuses the
/// whole uninstall (nothing written).
fn plan_hooks_file(
    root: &Root,
    leader: &Path,
    file: &'static str,
    binaries: &[PathBuf],
    git: Option<&str>,
    plan: &mut Vec<Action>,
) -> Result<(), String> {
    plan_hooks_file_as(root, leader, file, false, binaries, git, plan)
}

/// [`plan_hooks_file`] for `.claude/settings.json` when `portable`: the
/// managed entries are the portable ones (`"$CLAUDE_PROJECT_DIR"/.agent-flow/
/// bin/af hook …`, design §32.x `feat/1b-multi` 1). The same tracked-file
/// rule holds — a tracked shared file is team configuration: uninstall
/// refuses (nothing written) and says how to unshare it first.
fn plan_hooks_file_as(
    root: &Root,
    leader: &Path,
    file: &'static str,
    portable: bool,
    binaries: &[PathBuf],
    git: Option<&str>,
    plan: &mut Vec<Action>,
) -> Result<(), String> {
    let bytes = match root.read(Path::new(file)) {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(()),
        Err(e) => {
            return Err(format!(
                "{file}: {e} (symlink or special file); nothing was written"
            ));
        }
    };
    let value = serde_json::from_slice::<Value>(&bytes)
        .map_err(|e| format!("{file}: not JSON ({e}); nothing was written"))?;
    let managed = |h: &Value| {
        h.get("command").and_then(Value::as_str).is_some_and(|c| {
            if portable {
                claude::is_managed_for(&claude::CLAUDE_SHARED, c, Path::new(""))
            } else {
                binaries.iter().any(|b| claude::is_managed(c, b))
            }
        })
    };
    let (value, removed) = claude::remove_hooks(value, managed)
        .map_err(|e| format!("{file}: {e}; nothing was written"))?;
    push_settings(
        file,
        bytes,
        value,
        !removed.is_empty(),
        portable,
        git,
        leader,
        plan,
    )
}

fn plan_agy_file(
    root: &Root,
    leader: &Path,
    binaries: &[PathBuf],
    git: Option<&str>,
    plan: &mut Vec<Action>,
) -> Result<(), String> {
    let file = crate::agy::FILE;
    let bytes = match root.read(Path::new(file)) {
        Ok(Some(b)) => b,
        Ok(None) => return Ok(()),
        Err(e) => {
            return Err(format!(
                "{file}: {e} (symlink or special file); nothing was written"
            ));
        }
    };
    let value = serde_json::from_slice::<Value>(&bytes)
        .map_err(|e| format!("{file}: not JSON ({e}); nothing was written"))?;
    let (value, removed) =
        crate::agy::remove_managed(value, |hook| crate::agy::is_managed_hook(hook, binaries))
            .map_err(|e| format!("{file}: {e}; nothing was written"))?;
    push_settings(file, bytes, value, removed > 0, false, git, leader, plan)
}

#[expect(
    clippy::too_many_arguments,
    reason = "one planned step of a hooks file; every field is a different input"
)]
fn push_settings(
    file: &'static str,
    bytes: Vec<u8>,
    value: Value,
    changed: bool,
    portable: bool,
    git: Option<&str>,
    leader: &Path,
    plan: &mut Vec<Action>,
) -> Result<(), String> {
    if !changed {
        return Ok(());
    }
    match git_tracks(git, leader, file) {
        Some(false) => {}
        Some(true) if portable => {
            return Err(format!(
                "{file} is tracked by git and holds the shared agent-flow registration (team \
                 configuration) — run `af install --registration local` first (it removes the \
                 portable entries; commit that change to stop sharing), then `af uninstall`; \
                 nothing was written"
            ));
        }
        Some(true) => {
            return Err(format!(
                "{file} is tracked by git; host registration must stay machine-local — nothing \
                 was written"
            ));
        }
        None => {
            return Err(format!(
                "git could not tell whether {file} is tracked; nothing was written"
            ));
        }
    }
    plan.push(Action::Settings {
        file,
        planned: fsutil::sha256_hex(&bytes),
        new: (!v1::is_empty(&value)).then(|| json_file(&value)),
        original: bytes,
    });
    Ok(())
}

/// Hold `worktree-create.lock` when it exists (a `start` in its write phase
/// holds it); never created here.
fn hold_creation_lock(layout: &Layout) -> Result<Option<File>, String> {
    let path = layout.runtime().join("worktree-create.lock");
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags((OFlags::NOFOLLOW | OFlags::CLOEXEC).bits() as i32)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(format!("{}: {e}", path.display())),
    };
    flock(&file, FlockOperation::NonBlockingLockExclusive).map_err(|_| {
        "a `start` is creating a run (worktree-create.lock is held); retry when it finishes — \
         nothing was written"
            .to_owned()
    })?;
    Ok(Some(file))
}

/// Run one uninstall from `cwd`. `lock` takes the ledger lock of a run
/// (held while the returned guard lives) for `--purge-state --apply`.
pub fn uninstall<G>(
    opts: &Options,
    cwd: &Path,
    env: &state_root::Env,
    check_state_root: impl FnOnce(&Path) -> Result<(), (String, u8)>,
    lock: impl Fn(&Path, &str) -> io::Result<G>,
) -> Outcome {
    let mut check = Some(check_state_root);
    let mut check_fn = |common: &Path| match check.take() {
        Some(f) => f(common),
        None => Ok(()),
    };
    let with_lock = |common: &Path,
                     run: &str,
                     body: &mut dyn FnMut() -> io::Result<bool>|
     -> Result<io::Result<bool>, io::Error> {
        let guard = lock(common, run)?;
        let res = body();
        drop(guard);
        Ok(res)
    };
    uninstall_inner(opts, cwd, env, &mut check_fn, &with_lock)
}

type StateRootCheck<'a> = &'a mut dyn FnMut(&Path) -> Result<(), (String, u8)>;
type PurgeLockFn<'a> = &'a dyn Fn(
    &Path,
    &str,
    &mut dyn FnMut() -> io::Result<bool>,
) -> Result<io::Result<bool>, io::Error>;

fn uninstall_inner(
    opts: &Options,
    cwd: &Path,
    env: &state_root::Env,
    check_state_root: StateRootCheck<'_>,
    with_lock: PurgeLockFn<'_>,
) -> Outcome {
    let mut out = Outcome::default();
    let home = state_root::home(env);
    let target = match target::resolve(opts.root.as_deref(), cwd, home.as_deref().ok()) {
        Ok(target) => target,
        Err(e) => return out.refuse(e),
    };
    let common = match &target {
        target::Target::Leader { common, .. } | target::Target::Linked { common, .. } => common,
    };
    if let Err((message, code)) = check_state_root(common) {
        out.stderr = format!("af: {message}\n");
        out.code = code;
        return out;
    }
    let (leader, common) = match target {
        target::Target::Leader { leader, common } => (leader, common),
        target::Target::Linked { leader, .. } => {
            return out.refuse(format!(
                "uninstall from the leader checkout: {} — nothing was written",
                leader.display()
            ));
        }
    };
    let layout = Layout::new(&leader, &common);
    if std::fs::symlink_metadata(layout.agent_flow()).is_ok_and(|m| !m.is_dir()) {
        return out.refuse(".agent-flow is not a directory (symlink or file); nothing was written");
    }
    if std::fs::symlink_metadata(layout.v1_kit_json()).is_ok() {
        return out.refuse(
            "a v1 installation (.agent-flow/kit.json) is present; `af uninstall` removes only a v2 \
             installation — nothing was written",
        );
    }
    let root = match Root::open(&leader) {
        Ok(r) => r,
        Err(e) => return out.refuse(format!("{}: {e}", leader.display())),
    };
    let _lease = match install::take_lease(&root, &layout) {
        Ok(l) => l,
        Err(e) => return out.refuse(format!("{e} — nothing was written")),
    };
    #[cfg(target_os = "linux")]
    let _retired_executable = if let Ok(Some(bytes)) = root.read(Path::new(BINARY))
        && crate::self_digest() != Some(fsutil::sha256_hex(&bytes).as_str())
    {
        match root.fence_executable_replacement(Path::new(BINARY), None) {
            Ok(fence) => fence,
            Err(e) => {
                return out.refuse(format!(
                    "cannot retire the installed executable: {e} — nothing was written"
                ));
            }
        }
    } else {
        None
    };
    let _creation = match hold_creation_lock(&layout) {
        Ok(f) => f,
        Err(e) => return out.refuse(e),
    };
    let runs = match active::runs(&leader, &layout.runtime()) {
        Ok(r) => r,
        Err(e) => {
            return out.refuse(format!(
                "cannot judge active runs: {e} — nothing was written"
            ));
        }
    };
    let busy: Vec<&active::RunState> = runs.iter().filter(|r| r.active()).collect();
    if !busy.is_empty() {
        let mut out = out;
        for run in &busy {
            out.stderr.push_str(&format!(
                "af uninstall: active run {} ({}) — let it finish or `af abort --run {}` first \
                 (a lost claim is not an ended run)\n",
                run.run,
                run.why(),
                run.run
            ));
        }
        return out.refuse("nothing was written");
    }

    // The records (strict; damage is never read as empty).
    let mut damaged: Vec<String> = Vec::new();
    let previous: Option<KitRecord> = match kitjson::read(&layout) {
        Installed::Missing => None,
        Installed::Present(record) => Some(record),
        Installed::Damaged(e) => {
            damaged.push(e);
            None
        }
    };
    let journal: Option<Journal> = install::read_journal(&layout).unwrap_or_else(|e| {
        damaged.push(e);
        None
    });
    let receipt: Option<Receipt> = install::read_receipt(&layout).unwrap_or_else(|e| {
        damaged.push(e);
        None
    });
    if std::fs::symlink_metadata(leader.join(RECOVER)).is_ok() {
        damaged.push("an `af install --recover` did not finish".to_owned());
    }
    if !damaged.is_empty() {
        return out.refuse(format!(
            "the installation records are damaged ({}) — nothing was written; run `af install \
             --recover` first (it keeps them under kit/corrupt-<n>/), then `af uninstall`",
            damaged.join("; ")
        ));
    }
    if let Some(j) = journal.as_ref().filter(|j| !j.committed && !j.uninstall) {
        return out.refuse(format!(
            "an install (generation {}) did not finish — run `af install` to finish it first, then \
             `af uninstall` (nothing was written)",
            j.generation
        ));
    }
    let resumed = journal.clone().filter(|j| !j.committed && j.uninstall);
    // The index bytes the last install wrote (its journal intent).
    let index_written: Option<String> = journal.as_ref().and_then(|j| {
        j.steps
            .iter()
            .rev()
            .find(|s| s.path == skills::INDEX)
            .map(|s| s.new_digest.clone())
    });
    let generation = match (&resumed, &previous) {
        (Some(j), _) => j.generation,
        (None, Some(p)) => p.generation() + 1,
        (None, None) => receipt.as_ref().map_or(1, |r| r.generation + 1),
    };

    // The controller git for the tracked-file judgements.
    let git: Option<String> = match previous.as_ref().and_then(|p| p.toolchain_path("git")) {
        Some(path) => Some(path.to_string_lossy().into_owned()),
        None => install::probe_git(
            &Default::default(),
            env,
            &install::excluded_roots(&layout, env),
        )
        .ok()
        .flatten(),
    };
    let binary = layout.binary();
    let mut binaries = vec![binary.clone()];
    if let Some(p) = &previous {
        binaries.push(p.binary_path());
    }

    // Plan: every disposition before the first write.
    let mut plan: Vec<Action> = Vec::new();
    // (a0) the host skill copies `af skill apply` owns (§32.x
    // feat/1b-skill-apply): only a copy still holding its recorded bytes (or
    // the bytes an unfinished apply's intent wrote) goes, after a byte-exact
    // copy; an edited one is kept and reported. The record goes with the kit
    // records; apply's journal and `skill-backups/` stay (like `backups/`).
    let skill_journal = txn::journal(&root, skill_export::JOURNAL).ok();
    let skill_record = match skill_export::read_record(&root) {
        Ok((Some(_), Some(files))) => {
            let mut copy_dirs: BTreeSet<String> = BTreeSet::new();
            for (rel, rec) in &files {
                if fsutil::unsafe_component(&leader, Path::new(rel)).is_some() {
                    plan.push(Action::Kept(format!("kept (symlinked path): {rel}")));
                    continue;
                }
                match root.read(Path::new(rel)) {
                    Err(_) => {
                        plan.push(Action::Kept(format!("kept (not a regular file): {rel}")));
                    }
                    Ok(None) => {}
                    Ok(Some(bytes)) => {
                        let digest = fsutil::sha256_hex(&bytes);
                        let recorded = rec["sha256"].as_str() == Some(digest.as_str())
                            || skill_journal
                                .as_ref()
                                .is_some_and(|j| j.accepted(rel).contains(&digest));
                        if recorded {
                            plan.push(owned(rel, digest, generation, git.as_deref(), &leader));
                        } else {
                            plan.push(Action::Kept(format!(
                                "kept (user-modified skill copy): {rel}"
                            )));
                        }
                    }
                }
                let dir = skill_export::dir_of(rel);
                copy_dirs.insert(format!("{dir}/agents"));
                copy_dirs.insert(dir);
            }
            let mut copy_dirs: Vec<String> = copy_dirs.into_iter().collect();
            af_core::sort::by_depth_desc(&mut copy_dirs);
            plan.extend(copy_dirs.into_iter().map(Action::Rmdir));
            for (_, root_dir) in skill_export::ROOTS {
                plan.push(Action::Rmdir(root_dir.to_owned()));
            }
            plan.push(Action::Rmdir(".agents".to_owned()));
            true
        }
        Ok((Some(_), None)) => {
            plan.push(Action::Kept(format!(
                "kept ({} does not read — the skill copies it named are kept): {}",
                skill_export::RECORD,
                skill_export::RECORD
            )));
            false
        }
        Ok((None, _)) => false,
        Err(e) => {
            return out.refuse(format!(
                "{}: {e}; nothing was written",
                skill_export::RECORD
            ));
        }
    };
    // (a) host registration.
    match std::fs::symlink_metadata(leader.join(".claude")) {
        Ok(m) if !m.is_dir() => plan.push(Action::Kept(
            "kept (symlinked path): .claude — install never writes through it".to_owned(),
        )),
        Ok(_) => {
            if let Err(e) = plan_hooks_file(
                &root,
                &leader,
                claude::SETTINGS,
                &binaries,
                git.as_deref(),
                &mut plan,
            ) {
                return out.refuse(e);
            }
            // (a″) the shared form (§32.x feat/1b-multi 1): portable entries
            // of `.claude/settings.json`, under the same tracked-file rule.
            if let Err(e) = plan_hooks_file_as(
                &root,
                &leader,
                claude::SHARED_SETTINGS,
                true,
                &binaries,
                git.as_deref(),
                &mut plan,
            ) {
                return out.refuse(e);
            }
            // (b) the entry link.
            if fsutil::unsafe_component(&leader, Path::new(".claude/skills")).is_none() {
                match link_to(
                    &leader,
                    claude::ENTRY_LINK,
                    &[PathBuf::from(install::ENTRY_TARGET)],
                ) {
                    Some(Ok(target)) => {
                        plan.push(Action::Unlink {
                            rel: claude::ENTRY_LINK.to_owned(),
                            target,
                        });
                    }
                    Some(Err(())) if previous.is_some() => plan.push(Action::Kept(format!(
                        "kept (not managed): {}",
                        claude::ENTRY_LINK
                    ))),
                    _ => {}
                }
                plan.push(Action::Rmdir(".claude/skills".to_owned()));
            }
            plan.push(Action::Rmdir(".claude".to_owned()));
        }
        Err(_) => {}
    }
    // (a′) the Codex hooks file and the generated OMP / Pi extensions
    // (§32.x feat/1b-codex-omp-adapters): the same rule as Claude's file; an
    // extension goes only while it holds the recorded (or generated) bytes.
    match std::fs::symlink_metadata(leader.join(".codex")) {
        Ok(m) if !m.is_dir() => plan.push(Action::Kept(
            "kept (symlinked path): .codex — install never writes through it".to_owned(),
        )),
        Ok(_) => {
            if let Err(e) = plan_hooks_file(
                &root,
                &leader,
                claude::CODEX_FILE,
                &binaries,
                git.as_deref(),
                &mut plan,
            ) {
                return out.refuse(e);
            }
            plan.push(Action::Rmdir(".codex".to_owned()));
        }
        Err(_) => {}
    }
    match std::fs::symlink_metadata(leader.join(".agents")) {
        Ok(m) if !m.is_dir() => plan.push(Action::Kept(
            "kept (symlinked path): .agents — install never writes through it".to_owned(),
        )),
        Ok(_) => {
            if let Err(e) = plan_agy_file(&root, &leader, &binaries, git.as_deref(), &mut plan) {
                return out.refuse(e);
            }
            plan.push(Action::Rmdir(".agents".to_owned()));
        }
        Err(_) => {}
    }
    for host in ["omp", "pi"] {
        let file = extension::file_of(host).expect("an extension host");
        let dir = Path::new(file).parent().expect("extensions/");
        if fsutil::unsafe_component(&leader, dir).is_some() {
            continue;
        }
        let recorded = previous
            .as_ref()
            .and_then(|p| p.value["host_registrations"][host]["asset_sha256"].as_str())
            .map(str::to_owned);
        match root.read(Path::new(file)) {
            Ok(Some(bytes)) => {
                let digest = fsutil::sha256_hex(&bytes);
                let generated = binaries
                    .iter()
                    .any(|b| bytes == extension::source(b, host).into_bytes());
                if recorded.as_deref() == Some(digest.as_str()) || generated {
                    plan.push(Action::Remove {
                        rel: file.to_owned(),
                        digest,
                        backup: None,
                        why: None,
                    });
                } else if recorded.is_some() {
                    plan.push(Action::Kept(format!(
                        "kept (differs from the recorded extension): {file}"
                    )));
                }
            }
            Ok(None) => {}
            Err(_) if recorded.is_some() => {
                plan.push(Action::Kept(format!("kept (not a regular file): {file}")))
            }
            Err(_) => {}
        }
        plan.push(Action::Rmdir(dir.to_string_lossy().into_owned()));
        if let Some(top) = dir.parent() {
            plan.push(Action::Rmdir(top.to_string_lossy().into_owned()));
        }
    }
    // (c) the launcher links.
    if fsutil::unsafe_component(&leader, Path::new(".agent-flow/bin")).is_none() {
        for name in ["af", "afx", "agent-flow"] {
            let rel = format!(".agent-flow/bin/{name}");
            match link_to(&leader, &rel, &binaries) {
                Some(Ok(target)) => {
                    plan.push(Action::Unlink { rel, target });
                }
                Some(Err(())) => plan.push(Action::Kept(format!("kept (not managed): {rel}"))),
                None => {}
            }
        }
        plan.push(Action::Rmdir(".agent-flow/bin".to_owned()));
    }
    // (d) the editable assets the receipt records, (e) the skill index.
    let mut dirs: BTreeSet<String> = BTreeSet::new();
    let index_bytes = (previous.is_some()
        && fsutil::unsafe_component(&leader, Path::new(skills::INDEX)).is_none())
    .then(|| fsutil::json_bytes(&skills::build(&leader, &install::kit_skill_names())));
    if let Some(receipt) = &receipt {
        for (rel, recorded) in &receipt.files {
            if !in_trees(rel) {
                continue;
            }
            if fsutil::unsafe_component(&leader, Path::new(rel)).is_some() {
                plan.push(Action::Kept(format!("kept (symlinked path): {rel}")));
                continue;
            }
            match root.read(Path::new(rel)) {
                Err(_) => plan.push(Action::Kept(format!("kept (not a regular file): {rel}"))),
                // Gone already (an interrupted uninstall): its directories may be left.
                Ok(None) => dirs.extend(parents_in_tree(rel)),
                Ok(Some(bytes)) => {
                    let digest = fsutil::sha256_hex(&bytes);
                    if &digest != recorded {
                        plan.push(Action::Kept(format!("kept (user-modified): {rel}")));
                        continue;
                    }
                    let action = owned(rel, digest, generation, git.as_deref(), &leader);
                    if matches!(action, Action::Remove { .. }) {
                        dirs.extend(parents_in_tree(rel));
                    }
                    plan.push(action);
                }
            }
        }
    } else if previous.is_none() && resumed.is_none() {
        plan.push(Action::Kept(
            "editable assets kept: no install receipt proves their ownership".to_owned(),
        ));
    }
    if let Some(expected) = index_bytes {
        match root.read(Path::new(skills::INDEX)) {
            Ok(Some(bytes))
                if bytes == expected
                    || index_written.as_deref() == Some(fsutil::sha256_hex(&bytes).as_str()) =>
            {
                plan.push(owned(
                    skills::INDEX,
                    fsutil::sha256_hex(&bytes),
                    generation,
                    git.as_deref(),
                    &leader,
                ))
            }
            Ok(Some(_)) | Err(_) => plan.push(Action::Kept(format!(
                "kept (not the generated index): {}",
                skills::INDEX
            ))),
            Ok(None) => {}
        }
    }
    let mut dirs: Vec<String> = dirs.into_iter().collect();
    af_core::sort::by_depth_desc(&mut dirs);
    plan.extend(dirs.into_iter().map(Action::Rmdir));
    for tree in TREES {
        plan.push(Action::Rmdir(tree.trim_end_matches('/').to_owned()));
    }
    // (f) stale claims of ended runs.
    for run in &runs {
        let ended = !run.damaged
            && run.replaced.is_none()
            && matches!(run.tail.as_deref(), Some("run.done" | "run.aborted"));
        if run.claim && ended {
            plan.push(Action::Claim {
                run: run.run.clone(),
            });
        } else if ended {
            // An interrupted uninstall may have left the emptied claim directory.
            plan.push(Action::Rmdir(format!(".agent-flow/runs/{}", run.run)));
        }
    }
    plan.push(Action::Rmdir(".agent-flow/runs".to_owned()));
    // (g) the exclude block.
    match root.read(Path::new(EXCLUDE)) {
        Err(e) => return out.refuse(format!("{EXCLUDE}: {e}; nothing was written")),
        Ok(None) => {}
        Ok(Some(bytes)) => {
            // The kit block, then `af skill apply`'s export block.
            let kit = match exclude::remove_block(&bytes) {
                Err(e) => return out.refuse(format!("{e}; nothing was written")),
                Ok(new) => new,
            };
            let base = kit.clone().unwrap_or_else(|| bytes.clone());
            let skills = match skill_export::exclude_with(&base, &BTreeSet::new()) {
                Err(e) => return out.refuse(format!("{e}; nothing was written")),
                Ok(new) => new,
            };
            if let Some(new) = skills.or(kit) {
                plan.push(Action::Exclude {
                    planned: fsutil::sha256_hex(&bytes),
                    new,
                });
            }
        }
    }
    // (h) the controller gitconfig.
    match root.read(Path::new(GITCONFIG_PATH)) {
        Ok(Some(bytes)) if bytes == GITCONFIG.as_bytes() => {
            plan.push(Action::Remove {
                rel: GITCONFIG_PATH.to_owned(),
                digest: fsutil::sha256_hex(&bytes),
                backup: None,
                why: None,
            });
        }
        Ok(Some(_)) => plan.push(Action::Kept(format!(
            "kept (differs from the kit file): {GITCONFIG_PATH}"
        ))),
        Err(_) => plan.push(Action::Kept(format!(
            "kept (not a regular file): {GITCONFIG_PATH}"
        ))),
        Ok(None) => {}
    }
    // (i) the installed binary and `kit/`.
    match root.read(Path::new(BINARY)) {
        Ok(Some(bytes)) => {
            let digest = fsutil::sha256_hex(&bytes);
            let meta_ok = std::fs::symlink_metadata(&binary).is_ok_and(|m| {
                m.uid() == rustix::process::geteuid().as_raw() && m.mode() & 0o022 == 0
            });
            let trusted = meta_ok
                && previous
                    .as_ref()
                    .is_some_and(|p| p.binary_sha256() == digest);
            plan.push(Action::Remove {
                rel: BINARY.to_owned(),
                digest,
                backup: (!trusted).then(|| backup_path(generation, BINARY)),
                why: (!trusted).then_some("the installed binary differs from its record"),
            });
        }
        Ok(None) => {}
        Err(_) => plan.push(Action::Kept(format!("kept (not a regular file): {BINARY}"))),
    }
    let kit_bin = format!("{KIT}/bin");
    if fsutil::unsafe_component(&leader, Path::new(&kit_bin)).is_none() {
        let rel = format!("{kit_bin}/afx");
        let mut afx_targets = binaries.clone();
        afx_targets.push(PathBuf::from("af"));
        match link_to(&leader, &rel, &afx_targets) {
            Some(Ok(target)) => {
                plan.push(Action::Unlink { rel, target });
            }
            Some(Err(())) => plan.push(Action::Kept(format!("kept (not managed): {rel}"))),
            None => {}
        }
    }
    for (dir, known) in [
        (kit_bin.as_str(), &["af", "afx"][..]),
        (
            KIT,
            &["bin", "kit.json", "kit-assets.json", "install.journal.json"][..],
        ),
    ] {
        if fsutil::unsafe_component(&leader, Path::new(dir)).is_some() {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(leader.join(dir)) else {
            continue;
        };
        let mut names: Vec<(String, bool)> = entries
            .flatten()
            .map(|e| {
                (
                    e.file_name().to_string_lossy().into_owned(),
                    e.file_type().is_ok_and(|t| t.is_dir()),
                )
            })
            .collect();
        af_core::sort::ord(&mut names);
        for (name, is_dir) in names {
            let rel = format!("{dir}/{name}");
            if known.contains(&name.as_str()) || fsutil::is_staging_name(&name) {
                continue;
            }
            let probe = name
                .strip_prefix(".probe-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            let corrupt = name
                .strip_prefix("corrupt-")
                .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()));
            if probe && !is_dir {
                plan.push(Action::Delete { rel, quiet: true });
            } else if corrupt && is_dir && dir == KIT {
                let mut files: Vec<String> = std::fs::read_dir(leader.join(&rel))
                    .map(|it| {
                        it.flatten()
                            .map(|e| e.file_name().to_string_lossy().into_owned())
                            .collect()
                    })
                    .unwrap_or_default();
                af_core::sort::ord(&mut files);
                for file in files {
                    let inner = format!("{rel}/{file}");
                    match root.read(Path::new(&inner)) {
                        Ok(Some(bytes)) => plan.push(Action::Remove {
                            backup: Some(backup_path(generation, &inner)),
                            digest: fsutil::sha256_hex(&bytes),
                            rel: inner,
                            why: None,
                        }),
                        _ => plan.push(Action::Kept(format!("kept (unknown): {inner}"))),
                    }
                }
                plan.push(Action::Rmdir(rel));
            } else {
                plan.push(Action::Kept(format!("kept (unknown): {rel}")));
            }
        }
    }
    if skill_record {
        plan.push(Action::Delete {
            rel: skill_export::RECORD.to_owned(),
            quiet: false,
        });
    }
    for rel in [RECEIPT, KIT_JSON] {
        if std::fs::symlink_metadata(leader.join(rel)).is_ok() {
            plan.push(Action::Delete {
                rel: rel.to_owned(),
                quiet: true,
            });
        }
    }
    // An emptied `kit/` (an uninstall stopped right before its last rmdir) is
    // finished too.
    let records = previous.is_some()
        || resumed.is_some()
        || journal_exists(&leader)
        || std::fs::symlink_metadata(leader.join(KIT)).is_ok_and(|m| m.is_dir());
    plan.push(Action::Rmdir(kit_bin.clone()));
    plan.push(Action::Rmdir(KIT.to_owned()));

    let nothing = !records && !plan.iter().any(Action::mutates);
    let residue = v1::scan(&leader);
    let purge_plan = if opts.purge {
        plan_purge(&layout, &runs, env)
    } else {
        Vec::new()
    };

    // `--purge-state` without `--apply`: the whole command as a report.
    if opts.purge && !opts.apply {
        if nothing {
            out.say(format!(
                "no agent-flow installation in {} — nothing to uninstall",
                leader.display()
            ));
        }
        for action in &plan {
            if let Some(line) = action.would() {
                out.say(line);
            }
        }
        for item in &purge_plan {
            out.say(match item {
                Purge::Run { run, archive, .. } => format!(
                    "would purge: run {run} (its ledger would be sealed in {} first)",
                    archive.display()
                ),
                Purge::Finish(name) => {
                    format!("would finish removing the remains of a purged run: {name}")
                }
                Purge::Kept(line) => line.clone(),
            });
        }
        for line in residue.entry_lines() {
            out.say(line);
        }
        for line in residue.report() {
            out.say(line);
        }
        out.say(
            "dry run: nothing was written (pass --apply with --purge-state to uninstall and purge)",
        );
        return out;
    }

    let mut lines: Vec<String> = Vec::new();
    if nothing {
        out.say(format!(
            "no agent-flow installation in {} — nothing to uninstall",
            leader.display()
        ));
    } else {
        if let Some(j) = &resumed {
            lines.push(format!("resuming uninstall generation {}", j.generation));
        }
        // The uninstall journal carries the intents it continues (the last
        // install's, or its own interrupted ones): the index proof survives.
        let carried = resumed.as_ref().or(journal.as_ref());
        let result = execute(&root, &leader, generation, carried, &plan, &mut lines);
        if let Err(e) = result {
            let message = e.to_string();
            for line in &lines {
                out.say(line);
            }
            if message.contains(CHANGED) {
                return out.refuse(format!(
                    "{message}: a file this uninstall planned to remove was edited meanwhile; it \
                     was kept and nothing after it was done — run `af uninstall` again (generation \
                     {generation} resumes)"
                ));
            }
            return out.fail(format!(
                "uninstall generation {generation} stopped: {message} (run `af uninstall` again \
                 to finish it, or `af install` to reinstall)"
            ));
        }
        out.say(match (&previous, &resumed) {
            (Some(p), _) => format!(
                "uninstalled agent-flow {} from {} (generation {generation})",
                p.version(),
                leader.display()
            ),
            (None, Some(_)) => format!(
                "finished an interrupted uninstall of {} (generation {generation})",
                leader.display()
            ),
            (None, None) => format!(
                "removed agent-flow leftovers from {} (no installation record)",
                leader.display()
            ),
        });
    }
    for line in lines {
        out.say(line);
    }

    if opts.purge {
        let mut lines = Vec::new();
        let result = execute_purge(&root, &layout, &purge_plan, with_lock, &mut lines);
        for line in lines {
            out.say(line);
        }
        if let Err(e) = result {
            return out.fail(format!(
                "purge stopped: {e} (run `af uninstall --purge-state --apply` again to finish it)"
            ));
        }
    }
    for line in residue.entry_lines() {
        out.say(line);
    }
    for line in residue.report() {
        out.say(line);
    }
    out
}

fn journal_exists(leader: &Path) -> bool {
    std::fs::symlink_metadata(leader.join(JOURNAL)).is_ok()
}

/// Carry out the plan (journal first; every removal re-checks its bytes).
fn execute(
    root: &Root,
    leader: &Path,
    generation: u64,
    carried: Option<&Journal>,
    plan: &[Action],
    lines: &mut Vec<String>,
) -> io::Result<()> {
    for rel in [
        ".agent-flow",
        ".claude",
        ".agents",
        ".omp/skills",
        ".codex",
        ".Codex",
        ".git/agent-flow/kit",
        ".git/info",
    ] {
        for name in root.sweep_staging(Path::new(rel))? {
            lines.push(format!("removed staging leftover: {name}"));
        }
    }
    root.ensure_dir(Path::new(KIT), 0o700)?;
    let mut writer = Writer {
        root,
        journal: Journal {
            generation,
            committed: false,
            started: carried
                .filter(|j| j.uninstall && !j.committed)
                .map_or_else(fsutil::now_rfc3339, |j| j.started.clone()),
            // Only the index intent of a finished install is carried (never a
            // binary intent: §32.6 — an old intent proves no ownership).
            steps: carried
                .map(|j| {
                    j.steps
                        .iter()
                        .filter(|s| j.uninstall || s.path == skills::INDEX)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default(),
            uninstall: true,
        },
    };
    writer.save_journal()?;
    for action in plan {
        match action {
            Action::Settings {
                file,
                planned,
                original,
                new,
            } => {
                let backup = writer.backup(
                    &format!(".agent-flow/backups/{generation}/host/{file}"),
                    original,
                    0o600,
                )?;
                match new {
                    Some(bytes) => {
                        writer.write(file, bytes, 0o644, Some(Some(planned)))?;
                        lines.push(format!(
                            "removed agent-flow hooks from {file} (backup: {backup})"
                        ));
                    }
                    None => {
                        root.remove_checked(Path::new(file), planned)?;
                        lines.push(format!(
                            "removed: {file} (only agent-flow hooks; backup: {backup})"
                        ));
                    }
                }
            }
            Action::Unlink { rel, target } => {
                if std::fs::read_link(leader.join(rel)).ok().as_ref() != Some(target) {
                    return Err(io::Error::other(format!("{rel}: {CHANGED}")));
                }
                root.remove(Path::new(rel))?;
                lines.push(format!("removed: {rel}"));
            }
            Action::Remove {
                rel,
                digest,
                backup,
                why,
            } => {
                let Some(current) = root.read(Path::new(rel))? else {
                    continue;
                };
                if &fsutil::sha256_hex(&current) != digest {
                    return Err(io::Error::other(format!("{rel}: {CHANGED}")));
                }
                // Records and binaries below `.git/` stay private (0600).
                let mode = if rel.starts_with(".git/") {
                    0o600
                } else {
                    0o644
                };
                let copy = match backup {
                    Some(slot) => Some(writer.backup(slot, &current, mode)?),
                    None => None,
                };
                root.remove_checked(Path::new(rel), digest)?;
                match (copy, why) {
                    (Some(copy), Some(why)) => {
                        lines.push(format!("backup: {copy} ({why})"));
                        lines.push(format!("removed: {rel}"));
                    }
                    (Some(copy), None) => lines.push(format!("removed: {rel} (backup: {copy})")),
                    (None, _) => lines.push(format!("removed: {rel}")),
                }
            }
            Action::Delete { rel, quiet } => {
                root.remove(Path::new(rel))?;
                if !quiet {
                    lines.push(format!("removed: {rel}"));
                }
            }
            Action::Claim { run } => {
                let dir = format!(".agent-flow/runs/{run}");
                root.remove(&Path::new(&dir).join("active"))?;
                root.remove_empty_dir(Path::new(&dir))?;
                lines.push(format!(
                    "removed stale claim: {dir}/active (the run has ended)"
                ));
            }
            Action::Exclude { planned, new } => {
                writer.write(EXCLUDE, new, 0o644, Some(Some(planned)))?;
                lines.push("removed the agent-flow block from .git/info/exclude".to_owned());
            }
            Action::Rmdir(rel) => {
                if rel == KIT {
                    // The journal goes last: until here a rerun resumes.
                    root.remove(Path::new(JOURNAL))?;
                }
                if fsutil::unsafe_component(leader, Path::new(rel)).is_none() {
                    root.remove_empty_dir(Path::new(rel))?;
                }
            }
            Action::Kept(line) => lines.push(line.clone()),
        }
    }
    // `.agent-flow` itself goes only when nothing (backups included) is left.
    root.remove_empty_dir(Path::new(".agent-flow"))?;
    Ok(())
}

/// Judge every run for `--purge-state` (nothing is written).
fn plan_purge(layout: &Layout, runs: &[active::RunState], env: &state_root::Env) -> Vec<Purge> {
    let mut out = Vec::new();
    let runs_dir = layout.runtime().join("runs");
    if active::replaced_runtime(&layout.runtime()).is_none()
        && let Ok(entries) = std::fs::read_dir(&runs_dir)
    {
        let mut names: Vec<String> = entries
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with(".purged-"))
            .collect();
        af_core::sort::ord(&mut names);
        out.extend(names.into_iter().map(Purge::Finish));
    }
    let state = state_root::state_root(env);
    let repo = repoid::read(&layout.common);
    for run in runs {
        let kept = |why: String| Purge::Kept(format!("kept: run {} ({why})", run.run));
        if run.replaced.is_some() {
            out.push(kept(
                "its run path was replaced (runtime_replaced) — nothing behind it is read".into(),
            ));
            continue;
        }
        if run.damaged || run.tail.is_none() {
            out.push(kept("ledger cannot be verified".into()));
            continue;
        }
        if !matches!(run.tail.as_deref(), Some("run.done" | "run.aborted")) {
            out.push(kept("active".into()));
            continue;
        }
        let start = layout
            .runtime()
            .join("starts")
            .join(format!("{}.json", run.run));
        if std::fs::symlink_metadata(&start).is_ok() {
            out.push(kept(format!(
                "an interrupted start journal is left — `af abort --run {}` closes it",
                run.run
            )));
            continue;
        }
        let ledger = runs_dir.join(&run.run).join("ledger.jsonl");
        let Ok(Some(bytes)) = fsutil::read_regular(&ledger) else {
            out.push(kept("ledger cannot be verified".into()));
            continue;
        };
        if let Some(ws) = ws_paths(&bytes, &run.run).into_iter().find(|p| {
            std::fs::symlink_metadata(p).is_ok() || registered(&layout.common, Path::new(p))
        }) {
            out.push(kept(format!(
                "workspace {ws} is still there; this release removes no workspace — the §7.5 \
                 cleanup judgement arrives with stage 3"
            )));
            continue;
        }
        let (state, repo) = match (&state, &repo) {
            (Ok(s), Ok(r)) => (s, r),
            (Err(e), _) => {
                out.push(kept(format!("the state root cannot be determined: {e}")));
                continue;
            }
            (_, Err(e)) => {
                out.push(kept(format!("the repository id is unusable: {e}")));
                continue;
            }
        };
        let archive = state.join("archive").join(repo).join(&run.run);
        if sealed_as(&archive, &seal_files(&bytes)) == Some(false) {
            out.push(kept(format!(
                "{} exists with other contents",
                archive.display()
            )));
            continue;
        }
        out.push(Purge::Run {
            run: run.run.clone(),
            digest: fsutil::sha256_hex(&bytes),
            archive,
        });
    }
    out
}

/// Carry out the purge plan: seal, release the claim, take the run out of
/// the judgement in one rename, then remove what was renamed.
fn execute_purge(
    root: &Root,
    layout: &Layout,
    plan: &[Purge],
    with_lock: PurgeLockFn<'_>,
    lines: &mut Vec<String>,
) -> io::Result<()> {
    let common = Root::open(&layout.common)?;
    let runs = Path::new("agent-flow").join("runs");
    for item in plan {
        match item {
            Purge::Kept(line) => lines.push(line.clone()),
            Purge::Finish(name) => {
                common.remove_tree(&runs.join(name))?;
                lines.push(format!(
                    "removed the remains of a purged run: {}",
                    layout.runtime().join("runs").join(name).display()
                ));
            }
            Purge::Run {
                run,
                digest,
                archive,
            } => {
                let gone = runs.join(format!(".purged-{run}"));
                let locked = with_lock(&layout.common, run, &mut || {
                    let ledger = layout.runtime().join("runs").join(run).join("ledger.jsonl");
                    let bytes = fsutil::read_regular(&ledger)?.unwrap_or_default();
                    if &fsutil::sha256_hex(&bytes) != digest {
                        lines.push(format!(
                            "kept: run {run} (its ledger changed since the plan)"
                        ));
                        return Ok(false);
                    }
                    let parent = archive.parent().expect("archive/<repo>/<run>");
                    seal(parent, run, &bytes)?;
                    let claim = format!(".agent-flow/runs/{run}");
                    if fsutil::unsafe_component(&layout.leader, Path::new(&claim)).is_some() {
                        lines.push(format!(
                            "kept: run {run} ({claim} is a symlink or not a directory)"
                        ));
                        return Ok(false);
                    }
                    root.remove_tree(Path::new(&claim))?;
                    common.remove_tree(&gone)?;
                    common.rename(&runs.join(run), &gone)?;
                    Ok(true)
                });
                let renamed = match locked {
                    Ok(Ok(renamed)) => renamed,
                    Ok(Err(e)) => return Err(e),
                    Err(e) => {
                        lines.push(format!("kept: run {run} (run lock: {e})"));
                        continue;
                    }
                };
                if !renamed {
                    continue;
                }
                common.remove_tree(&gone)?;
                lines.push(format!(
                    "purged: run {run} (ledger sealed in {})",
                    archive.display()
                ));
            }
        }
    }
    common.remove_empty_dir(&runs)?;
    root.remove_empty_dir(Path::new(".agent-flow/runs"))?;
    root.remove_empty_dir(Path::new(".agent-flow"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fsutil::faults;
    use crate::install::{Options as InstallOptions, Origin};
    use std::collections::BTreeMap;
    use std::fs;
    use std::process::Command;

    fn serial() -> std::sync::MutexGuard<'static, ()> {
        faults::serial()
    }

    /// A real git repository (the tracked-file judgement asks git); the
    /// fork happens under the crate-wide test lock like every install().
    fn repo(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("af-uninstall-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(format!("{}-state", dir.display()));
        fs::create_dir_all(&dir).unwrap();
        let init = {
            let _serial = serial();
            Command::new("/usr/bin/git")
                .args(["init", "-q"])
                .current_dir(&dir)
                .env_clear()
                .status()
                .unwrap()
        };
        assert!(init.success());
        fs::canonicalize(&dir).unwrap()
    }

    fn cleanup(leader: &Path) {
        fs::remove_dir_all(leader).unwrap();
        let _ = fs::remove_dir_all(format!("{}-state", leader.display()));
    }

    fn install_opts(claude: bool) -> InstallOptions {
        InstallOptions {
            claude,
            hooks: true,
            ci: !claude,
            toolchain: [("git".to_owned(), PathBuf::from("/usr/bin/git"))].into(),
            ..InstallOptions::default()
        }
    }

    fn run_install(leader: &Path, bytes: &[u8], claude: bool) -> install::Outcome {
        let origin = Origin {
            path: Path::new("/opt/af-origin"),
            bytes,
            version: "2.0.0-alpha.0",
        };
        let _serial = serial();
        install::install(
            &install_opts(claude),
            leader,
            &state_root::Env::default(),
            &origin,
        )
    }

    fn env(leader: &Path) -> state_root::Env {
        state_root::Env {
            state_root: Some(format!("{}-state", leader.display())),
            ..state_root::Env::default()
        }
    }

    fn run_uninstall(leader: &Path, purge: bool) -> Outcome {
        let opts = Options {
            root: None,
            purge,
            apply: purge,
        };
        let _serial = serial();
        uninstall(&opts, leader, &env(leader), |_| Ok(()), |_, _| Ok(()))
    }

    /// A sealed ledger ending in `run.aborted` (`ws` recorded when given).
    fn ledger(run: &str, ws: Option<&Path>) -> Vec<u8> {
        let rec = |kind: &str, payload: Value| {
            json!({"ts": "t", "type": kind, "run": run, "schema": 1,
                   "actor": {"kind": "controller"}, "payload": payload})
            .as_object()
            .unwrap()
            .clone()
        };
        let created = rec(
            "run.created",
            json!({
                "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                "prompt_protocol_digest": "q", "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none", "integration_base_oid": "a",
                "cost": {"coverage": "controller_spawned_only"}}),
        );
        let mut bytes = af_core::ledger::seal_genesis(run, created).unwrap();
        if let Some(ws) = ws {
            let allocated = rec(
                "ws.allocated",
                json!({"ws": format!("int-{run}"), "kind": "integration",
                       "path": ws.to_string_lossy(), "branch": format!("int-{run}"),
                       "base_oid": "a", "host_registrations": null}),
            );
            let line = af_core::seal_next(&bytes, run, allocated).unwrap();
            bytes.extend(line);
        }
        let aborted = rec(
            "run.aborted",
            json!({"authorized_by": {"kind": "human", "channel": "chat", "session_id": null,
                                     "turn_ref": null},
                   "recorded_by": {"kind": "controller"}}),
        );
        let line = af_core::seal_next(&bytes, run, aborted).unwrap();
        bytes.extend(line);
        bytes
    }

    fn add_run(leader: &Path, n: u8, ws: Option<&Path>, claim: bool) -> String {
        let run = format!("0192f3a4-5b6c-7000-8000-0000000000{n:02}");
        let dir = leader.join(".git/agent-flow/runs").join(&run);
        fs::create_dir_all(dir.join("render")).unwrap();
        fs::write(dir.join("ledger.jsonl"), ledger(&run, ws)).unwrap();
        fs::write(dir.join("bindings.jsonl"), b"{\"schema\":1}\n").unwrap();
        fs::write(dir.join("render/work.md"), b"render\n").unwrap();
        if claim {
            let claim = leader.join(".agent-flow/runs").join(&run);
            fs::create_dir_all(&claim).unwrap();
            fs::write(claim.join("active"), b"{}\n").unwrap();
        }
        run
    }

    const ORIGIN_A: &[u8] = b"#!/bin/sh\n# origin-A\n";
    const CUSTOM: &str = "./custom-hook.sh";
    const USER_SKILL: &[u8] = b"---\nname: agent-flow\n---\n# team rules\n";
    const TAMPERED: &[u8] = b"#!/bin/sh\necho tampered\n";
    const DAMAGED: &[u8] = b"{damaged record";
    const SKILL: &str = ".agent-flow/skills/agent-flow/SKILL.md";
    const COPY: &[u8] = b"---\nname: house-rules\n---\n# derived copy\n";
    const EDITED: &[u8] = b"# my edit of a copy\n";
    const COPY_AT: &str = ".claude/skills/house-rules/SKILL.md";
    const EDITED_AT: &str = ".claude/skills/edited/SKILL.md";
    const SKILL_JOURNAL: &[u8] =
        b"{\"txn\":1,\"state\":\"intent\",\"steps\":[]}\n{\"txn\":1,\"state\":\"committed\"}\n";

    /// What `af skill apply` leaves (§32.x feat/1b-skill-apply): an owned
    /// copy, an owned copy the user edited, the record, the exclude block,
    /// the journal and a backup.
    fn apply_exports(leader: &Path) {
        for (rel, bytes) in [(COPY_AT, COPY), (EDITED_AT, EDITED)] {
            fs::create_dir_all(leader.join(rel).parent().unwrap()).unwrap();
            fs::write(leader.join(rel), bytes).unwrap();
        }
        let record = json!({"schema": 1, "files": {
            COPY_AT: {"sha256": fsutil::sha256_hex(COPY), "name": "house-rules", "hosts": ["claude"], "stripped": []},
            EDITED_AT: {"sha256": fsutil::sha256_hex(COPY), "name": "edited", "hosts": ["claude"], "stripped": []},
        }});
        fs::write(
            leader.join(skill_export::RECORD),
            fsutil::json_bytes(&record),
        )
        .unwrap();
        let dirs: BTreeSet<String> = [
            ".claude/skills/edited".to_owned(),
            ".claude/skills/house-rules".to_owned(),
        ]
        .into();
        let exclude = fs::read(leader.join(EXCLUDE)).unwrap();
        let with = skill_export::exclude_with(&exclude, &dirs)
            .unwrap()
            .unwrap();
        fs::write(leader.join(EXCLUDE), with).unwrap();
        fs::write(leader.join(skill_export::JOURNAL), SKILL_JOURNAL).unwrap();
        let backup = leader
            .join(skill_export::BACKUPS)
            .join("1/.claude/skills/old/SKILL.md");
        fs::create_dir_all(backup.parent().unwrap()).unwrap();
        fs::write(backup, COPY).unwrap();
    }

    /// An installation with a custom host hook, a user exclude line, a user
    /// edit, an ended run with its stale claim and (when `tamper`) a binary
    /// that differs from its record plus a `kit/corrupt-1/` archive.
    fn setup(name: &str, tamper: bool) -> PathBuf {
        let leader = repo(name);
        let settings = json!({"hooks": {"PreToolUse": [{"matcher": "Bash",
                              "hooks": [{"type": "command", "command": CUSTOM}]}]}, "env": {"A": "1"}});
        fs::create_dir_all(leader.join(".claude")).unwrap();
        fs::write(leader.join(claude::SETTINGS), json_file(&settings)).unwrap();
        let exclude = leader.join(EXCLUDE);
        let mut bytes = fs::read(&exclude).unwrap_or_default();
        bytes.extend_from_slice(b"*.tmp\n");
        fs::write(&exclude, bytes).unwrap();
        faults::arm(None);
        let installed = run_install(&leader, ORIGIN_A, true);
        assert_eq!(installed.code, 0, "{}", installed.stderr);
        fs::write(leader.join(SKILL), USER_SKILL).unwrap();
        apply_exports(&leader);
        add_run(&leader, 1, None, true);
        if tamper {
            fs::write(leader.join(BINARY), TAMPERED).unwrap();
            fs::create_dir_all(leader.join(KIT).join("corrupt-1")).unwrap();
            fs::write(leader.join(KIT).join("corrupt-1/kit.json"), DAMAGED).unwrap();
        }
        leader
    }

    /// Every entry below the checkout's managed places (bytes or link
    /// target), the leader path normalised; the repository id is random.
    fn state(leader: &Path) -> BTreeMap<String, Vec<u8>> {
        fn walk(dir: &Path, base: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
            let Ok(entries) = fs::read_dir(dir) else {
                return;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                let rel = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                let meta = fs::symlink_metadata(&path).unwrap();
                if meta.file_type().is_symlink() {
                    let target = fs::read_link(&path).unwrap();
                    out.insert(rel, format!("-> {}", target.display()).into_bytes());
                } else if meta.is_dir() {
                    out.insert(format!("{rel}/"), Vec::new());
                    walk(&path, base, out);
                } else {
                    out.insert(rel, fs::read(&path).unwrap());
                }
            }
        }
        let mut out = BTreeMap::new();
        for top in [".agent-flow", ".claude", ".git/agent-flow"] {
            walk(&leader.join(top), leader, &mut out);
        }
        out.remove(".git/agent-flow/repo-id");
        out.insert(EXCLUDE.to_owned(), fs::read(leader.join(EXCLUDE)).unwrap());
        let needle = leader.to_string_lossy().into_owned();
        out.into_iter()
            .map(|(k, v)| {
                let text = String::from_utf8_lossy(&v).replace(&needle, "<leader>");
                (k, text.into_bytes())
            })
            .collect()
    }

    /// The entries two states disagree on (for readable failures).
    fn diff(a: &BTreeMap<String, Vec<u8>>, b: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
        let keys: BTreeSet<&String> = a.keys().chain(b.keys()).collect();
        keys.into_iter()
            .filter(|k| a.get(*k) != b.get(*k))
            .map(|k| {
                format!(
                    "{k}: {:?} != {:?}",
                    a.get(k).map(|v| String::from_utf8_lossy(v).into_owned()),
                    b.get(k).map(|v| String::from_utf8_lossy(v).into_owned())
                )
            })
            .collect()
    }

    fn holds(state: &BTreeMap<String, Vec<u8>>, needle: &[u8]) -> bool {
        state
            .values()
            .any(|v| v.windows(needle.len()).any(|w| w == needle))
    }

    /// An uninstall interrupted before each durable mutation: the next
    /// uninstall converges on the uninterrupted result; at every point the
    /// user's bytes (an edited skill, a custom hook, the exclude line, a
    /// binary that differs from its record, a damaged record) are in place
    /// or under `.agent-flow/backups/`; an `af install` after the crash
    /// resumes the same generation as an install (§32.x feat/1b-uninstall-v1).
    #[test]
    fn every_uninstall_crash_point_resumes_and_keeps_user_bytes() {
        let reference = setup("reference", true);
        faults::arm(None);
        let clean = run_uninstall(&reference, false);
        assert_eq!(clean.code, 0, "{}", clean.stderr);
        let expected = state(&reference);
        assert!(!reference.join(KIT).exists());
        assert!(!reference.join(".agent-flow/runs").exists());
        assert!(fs::read(reference.join(SKILL)).unwrap() == USER_SKILL);
        let settings: Value =
            serde_json::from_slice(&fs::read(reference.join(claude::SETTINGS)).unwrap()).unwrap();
        assert_eq!(settings["env"], json!({"A": "1"}));
        assert_eq!(
            fs::read(reference.join(".agent-flow/backups/2/kit/bin/af")).unwrap(),
            TAMPERED
        );
        // apply's owned copy went after a byte-exact copy; the edited one,
        // apply's journal and backups stay; the record and its exclude block go.
        assert!(!reference.join(COPY_AT).exists());
        assert!(!reference.join(".claude/skills/house-rules").exists());
        assert_eq!(
            fs::read(reference.join(".agent-flow/backups/2/.claude/skills/house-rules/SKILL.md"))
                .unwrap(),
            COPY
        );
        assert_eq!(fs::read(reference.join(EDITED_AT)).unwrap(), EDITED);
        assert!(!reference.join(skill_export::RECORD).exists());
        assert_eq!(
            fs::read(reference.join(skill_export::JOURNAL)).unwrap(),
            SKILL_JOURNAL
        );
        assert!(
            reference
                .join(skill_export::BACKUPS)
                .join("1/.claude/skills/old/SKILL.md")
                .exists()
        );
        let exclude = fs::read_to_string(reference.join(EXCLUDE)).unwrap();
        assert!(!exclude.contains(skill_export::EXCLUDE_BEGIN) && exclude.contains("*.tmp"));
        let counting = setup("count", true);
        faults::arm(None);
        assert_eq!(run_uninstall(&counting, false).code, 0);
        let total = faults::count();
        assert!(total > 10, "{total}");
        cleanup(&counting);
        for n in 1..=total {
            let leader = setup(&format!("crash-{n}"), true);
            faults::arm(Some(n));
            let crashed = run_uninstall(&leader, false);
            assert_ne!(crashed.code, 0, "crash point {n} did not interrupt");
            faults::arm(None);
            let now = state(&leader);
            for bytes in [
                USER_SKILL,
                TAMPERED,
                DAMAGED,
                CUSTOM.as_bytes(),
                b"*.tmp\n",
                COPY,
                EDITED,
            ] {
                assert!(holds(&now, bytes), "crash point {n} lost {bytes:?}");
            }
            let resumed = run_uninstall(&leader, false);
            assert_eq!(resumed.code, 0, "crash point {n}: {}", resumed.stderr);
            let got = state(&leader);
            assert!(
                got == expected,
                "crash point {n}: {:#?}",
                diff(&got, &expected)
            );
            cleanup(&leader);
        }
        cleanup(&reference);

        // An install after an interrupted uninstall reinstalls it.
        let counting = setup("install-count", false);
        faults::arm(None);
        assert_eq!(run_uninstall(&counting, false).code, 0);
        let total = faults::count();
        cleanup(&counting);
        for n in 1..=total {
            let leader = setup(&format!("install-crash-{n}"), false);
            faults::arm(Some(n));
            assert_ne!(run_uninstall(&leader, false).code, 0, "crash point {n}");
            faults::arm(None);
            let reinstalled = run_install(&leader, ORIGIN_A, true);
            assert_eq!(
                reinstalled.code, 0,
                "crash point {n}: {}",
                reinstalled.stderr
            );
            let journal = install::read_journal(&Layout::new(&leader, &leader.join(".git")))
                .unwrap()
                .unwrap();
            assert!(journal.committed && !journal.uninstall, "crash point {n}");
            assert!(
                leader.join(".agent-flow/bin/af").is_symlink(),
                "crash point {n}"
            );
            cleanup(&leader);
        }
    }

    /// `--purge-state --apply` interrupted before each durable mutation: the
    /// next one converges; a ledger is always in the runtime root or sealed
    /// in the state root archive; a run whose workspace is still there and
    /// that workspace are never touched.
    #[test]
    fn every_purge_crash_point_converges_on_rerun() {
        let purge_setup = |name: &str| {
            let leader = repo(name);
            faults::arm(None);
            assert_eq!(run_install(&leader, ORIGIN_A, false).code, 0);
            let ws = leader.join("../").join(format!(
                "{}-ws",
                leader.file_name().unwrap().to_string_lossy()
            ));
            let _ = fs::remove_dir_all(&ws);
            fs::create_dir_all(&ws).unwrap();
            fs::write(ws.join("work.txt"), b"uncommitted\n").unwrap();
            let ws = fs::canonicalize(&ws).unwrap();
            let gone = [
                add_run(&leader, 2, Some(&leader.join("no-such-ws")), true),
                add_run(&leader, 3, None, false),
            ];
            let kept = add_run(&leader, 4, Some(&ws), false);
            (leader, gone, kept, ws)
        };
        let archived = |leader: &Path, run: &str| -> Option<Vec<u8>> {
            let root = PathBuf::from(format!("{}-state", leader.display())).join("archive");
            let repo = fs::read_dir(&root).ok()?.flatten().next()?.path();
            fs::read(repo.join(run).join("ledger.jsonl")).ok()
        };
        let (counting, _, _, ws) = purge_setup("purge-count");
        faults::arm(None);
        let clean = run_uninstall(&counting, true);
        assert_eq!(clean.code, 0, "{}", clean.stderr);
        let total = faults::count();
        cleanup(&counting);
        fs::remove_dir_all(&ws).unwrap();
        for n in 1..=total {
            let (leader, gone, kept, ws) = purge_setup(&format!("purge-crash-{n}"));
            let ledgers: Vec<Vec<u8>> = gone
                .iter()
                .map(|r| {
                    fs::read(
                        leader
                            .join(".git/agent-flow/runs")
                            .join(r)
                            .join("ledger.jsonl"),
                    )
                    .unwrap()
                })
                .collect();
            faults::arm(Some(n));
            assert_ne!(run_uninstall(&leader, true).code, 0, "crash point {n}");
            faults::arm(None);
            for (run, bytes) in gone.iter().zip(&ledgers) {
                let here = fs::read(
                    leader
                        .join(".git/agent-flow/runs")
                        .join(run)
                        .join("ledger.jsonl"),
                )
                .ok();
                assert!(
                    here.as_ref() == Some(bytes) || archived(&leader, run).as_ref() == Some(bytes),
                    "crash point {n} lost the ledger of {run}"
                );
            }
            let again = run_uninstall(&leader, true);
            assert_eq!(again.code, 0, "crash point {n}: {}", again.stderr);
            for (run, bytes) in gone.iter().zip(&ledgers) {
                assert!(
                    !leader.join(".git/agent-flow/runs").join(run).exists(),
                    "crash point {n}"
                );
                assert_eq!(
                    archived(&leader, run).as_ref(),
                    Some(bytes),
                    "crash point {n}"
                );
            }
            let names: Vec<String> = fs::read_dir(leader.join(".git/agent-flow/runs"))
                .unwrap()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            assert_eq!(names, vec![kept.clone()], "crash point {n}");
            assert_eq!(fs::read(ws.join("work.txt")).unwrap(), b"uncommitted\n");
            assert!(!leader.join(".agent-flow/runs").exists(), "crash point {n}");
            assert!(leader.join(".git/agent-flow/install.lock").exists());
            cleanup(&leader);
            fs::remove_dir_all(&ws).unwrap();
        }
    }
}
