//! The start journal `<common>/agent-flow/starts/<run>.json` (design §6·§14.1
//! v2.10.10, Codex 4·B5).
//!
//! `start` writes its journal under the workspace-creation lock before any
//! external effect and records each effect's *intent* before taking it (the
//! branch, the checkout, the central dirs, the adopted checkout's
//! `.agent-flow/` and SPEC, the run directory, the claim). A failed start
//! undoes exactly what its journal names; a start killed at any step leaves
//! the journal, which `status` reports as `interrupted_starts` and the next
//! `start` undoes under the same lock (every journal it sees there belongs to
//! a dead process). A journal is removed only after its undo completed, so a
//! partial undo is retried — no human file edit (INV-9).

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
    pub agent_flow_dir: bool,
    #[serde(default)]
    pub spec_digest: Option<String>,
    #[serde(default)]
    pub run_dir: bool,
    #[serde(default)]
    pub claim: bool,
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

impl Journal {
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

    fn remove(&self, common: &Path) -> io::Result<()> {
        match fs::remove_file(path(common, &self.run)) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let _ = fs::remove_dir(dir(common));
        Ok(())
    }

    /// The journal is done: the start completed.
    pub fn finish(&self, common: &Path) -> io::Result<()> {
        self.remove(common)
    }

    /// Undo every effect the journal names, newest first. Every step is
    /// tried; the journal is removed only when all of them succeeded, so a
    /// partial undo is retried by the next start. `Err` names the first
    /// step that did not.
    pub fn undo(&self, ctl: &Ctl, leader: &Path, common: &Path) -> Result<(), String> {
        let ws = Path::new(&self.ws);
        let mut first: Option<String> = None;
        let mut note = |r: Result<(), String>| {
            if let Err(e) = r {
                first.get_or_insert(e);
            }
        };
        let gone = |e: &io::Error| {
            matches!(
                e.kind(),
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
            )
        };
        if self.claim {
            note(match claim::release(leader, &self.run) {
                Ok(_) => Ok(()),
                Err(e) if gone(&e) => Ok(()),
                Err(e) => Err(format!("claim: {e}")),
            });
        }
        if self.run_dir {
            let runs = common.join("agent-flow").join("runs").join(&self.run);
            note(match fs::remove_dir_all(&runs) {
                Ok(()) => Ok(()),
                Err(e) if gone(&e) => Ok(()),
                Err(e) => Err(format!("run directory: {e}")),
            });
        }
        if let Some(digest) = &self.spec_digest {
            let spec = ws.join(".agent-flow").join("spec.md");
            // Only the SPEC this start wrote (same bytes), never through a symlink.
            if fs::symlink_metadata(ws.join(".agent-flow")).is_ok_and(|m| m.is_dir())
                && let Ok(Some(bytes)) = af_install::fsutil::read_regular(&spec)
                && af_core::ledger::sha256_hex(&bytes) == *digest
            {
                note(fs::remove_file(&spec).map_err(|e| format!("spec: {e}")));
            }
        }
        if self.agent_flow_dir {
            let _ = fs::remove_dir(ws.join(".agent-flow"));
        }
        if !self.reuse {
            if self.worktree_added {
                if af_boundary::repo::registration(common, ws).is_some() {
                    note(
                        ctl.mutate(leader, &["worktree", "remove", "--force", "--", &self.ws])
                            .map(|_| ())
                            .map_err(|e| format!("git worktree remove: {e}")),
                    );
                } else if fs::symlink_metadata(ws).is_ok_and(|m| m.is_dir()) {
                    // A checkout directory git did not register (killed mid-add).
                    note(fs::remove_dir_all(ws).map_err(|e| format!("workspace: {e}")));
                }
            }
            if self.branch_created {
                note(match ctl.commit_of(leader, &self.branch) {
                    // Only while it still points at the base this start gave it.
                    Ok(Some(_)) => ctl
                        .mutate(leader, &["update-ref", "-d", &self.branch, &self.base])
                        .map(|_| ())
                        .map_err(|e| format!("git update-ref -d: {e}")),
                    Ok(None) => Ok(()),
                    Err(e) => Err(format!("git: {e}")),
                });
            }
            for d in self.dirs.iter().rev() {
                let _ = fs::remove_dir(d);
            }
        }
        match first {
            Some(e) => Err(e),
            None => self.remove(common).map_err(|e| format!("journal: {e}")),
        }
    }
}

/// Every journal of the repository: `(run, journal or None when unreadable)`.
pub fn list(common: &Path) -> Vec<(String, Option<Journal>)> {
    let Ok(entries) = fs::read_dir(dir(common)) else {
        return Vec::new();
    };
    let mut out: Vec<(String, Option<Journal>)> = entries
        .filter_map(Result::ok)
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let run = name.strip_suffix(".json")?.to_owned();
            crate::runsel::is_uuidv7(&run).then_some(run)
        })
        .map(|run| {
            let parsed = af_install::fsutil::read_regular(&path(common, &run))
                .ok()
                .flatten()
                .and_then(|b| serde_json::from_slice::<Journal>(&b).ok())
                .filter(|j| j.run == run);
            (run, parsed)
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// `status.interrupted_starts`: the journals no live `start` holds (the
/// creation lock is free), as `{run, ws}` (`ws: null` when unreadable).
pub fn interrupted(common: &Path) -> Value {
    let journals = list(common);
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
        .map(|(run, j)| match j {
            Some(j) => json!({"run": run, "ws": j.ws, "recovery": "the next `af start` undoes it"}),
            None => json!({"run": run, "ws": null, "damaged": true}),
        })
        .collect();
    drop(lock);
    json!(rows)
}

/// Undo every interrupted start (called under the creation lock).
pub fn recover(ctl: &Ctl, leader: &Path, common: &Path) -> Result<(), String> {
    for (run, journal) in list(common) {
        if let Some(j) = journal {
            j.undo(ctl, leader, common).map_err(|e| {
                format!("the interrupted start of run {run} could not be undone: {e}")
            })?;
        }
    }
    Ok(())
}
