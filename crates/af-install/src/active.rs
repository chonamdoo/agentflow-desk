//! Durable active-run judgement (packaging r1 §5.1 (4) G9, multi r1 D-M16, #216).
//!
//! A run is active when it has a claim (`<leader>/.agent-flow/runs/<id>/active`)
//! or a ledger (`<common>/agent-flow/runs/<id>/ledger.jsonl`) whose tail is
//! not `run.done`/`run.aborted`, or a damaged ledger without the abort
//! marker `aborted.json`. A lost claim is not inactivity (the ledger still
//! decides); a claim whose ledger tail is terminal is stale — reported, not
//! counted.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Which component of `<common>/agent-flow/runs/<run>` was replaced.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// The runtime root `<common>/agent-flow` (shared by every run).
    Root,
    /// `runs/` (shared by every run).
    Runs,
    /// The run directory itself.
    Run,
}

impl Scope {
    pub fn shared(self) -> bool {
        self != Scope::Run
    }
}

/// A path component of the run that exists but is no real directory
/// (design G44, §32.x `fix/1a-runtime-replaced-symlink`): judged by `lstat`
/// only, never followed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replaced {
    pub scope: Scope,
    pub path: PathBuf,
    /// The link's target string (`readlink`, display only); `None` when the
    /// component is no symlink.
    pub link: Option<PathBuf>,
}

impl Replaced {
    /// The `recovery.detail` / error text naming the component and the exit.
    pub fn detail(&self, run: &str) -> String {
        let what = match &self.link {
            Some(target) => format!("is a symbolic link to {} — not followed", target.display()),
            None => "is not a directory".to_owned(),
        };
        let shared = if self.scope.shared() {
            " (shared by every run)"
        } else {
            ""
        };
        format!(
            "{}{shared} {what}; the run state behind it cannot be trusted (runtime_replaced) — \
             end the run with `af abort --run {run}`",
            self.path.display()
        )
    }
}

fn replaced_at(scope: Scope, path: PathBuf) -> Option<Replaced> {
    let meta = fs::symlink_metadata(&path).ok()?;
    if meta.is_dir() {
        return None;
    }
    let link = meta
        .file_type()
        .is_symlink()
        .then(|| fs::read_link(&path).ok())
        .flatten();
    Some(Replaced { scope, path, link })
}

/// The replaced component shared by every run (`runtime` or `runtime/runs`).
pub fn replaced_runtime(runtime: &Path) -> Option<Replaced> {
    replaced_at(Scope::Root, runtime.to_path_buf())
        .or_else(|| replaced_at(Scope::Runs, runtime.join("runs")))
}

/// The first replaced component of the path of `run`, from the top.
pub fn replaced(runtime: &Path, run: &str) -> Option<Replaced> {
    replaced_runtime(runtime).or_else(|| replaced_at(Scope::Run, runtime.join("runs").join(run)))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunState {
    pub run: String,
    pub claim: bool,
    /// `None` when the run has no ledger directory.
    pub tail: Option<String>,
    pub damaged: bool,
    pub abort_marker: bool,
    /// `next()` of the ledger (`None` without a ledger directory).
    pub decision: Option<af_core::Decision>,
    /// A replaced path component: nothing behind it was read.
    pub replaced: Option<Replaced>,
}

impl RunState {
    pub fn active(&self) -> bool {
        if self.replaced.is_some() {
            return true;
        }
        if self.damaged {
            return !self.abort_marker;
        }
        match self.tail.as_deref() {
            Some("run.done" | "run.aborted") => false,
            Some(_) => true,
            None => self.claim,
        }
    }

    pub fn stale_claim(&self) -> bool {
        self.claim && !self.active()
    }

    pub fn why(&self) -> &'static str {
        if self.replaced.is_some() {
            "run path replaced (runtime_replaced)"
        } else if self.damaged {
            "ledger damaged, no abort marker"
        } else if self.tail.is_none() {
            "claim without a ledger"
        } else {
            "ledger tail is not terminal"
        }
    }
}

fn entries(dir: &Path) -> io::Result<Vec<String>> {
    match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e),
        Ok(read) => {
            let mut out = Vec::new();
            for entry in read {
                let entry = entry?;
                if let Some(name) = entry.file_name().to_str()
                    && !name.starts_with('.')
                {
                    out.push(name.to_owned());
                }
            }
            Ok(out)
        }
    }
}

/// Every run known from claims or ledgers, sorted by id. A replaced
/// `runtime` or `runs/` is never listed (the runs come from their claims);
/// a replaced run directory is a run without reading behind it.
pub fn runs(leader: &Path, runtime: &Path) -> io::Result<Vec<RunState>> {
    let claims_dir = leader.join(".agent-flow").join("runs");
    let ledgers_dir = runtime.join("runs");
    let mut ids = entries(&claims_dir)?;
    if replaced_runtime(runtime).is_none() {
        ids.extend(entries(&ledgers_dir)?);
    }
    ids.sort();
    ids.dedup();
    let mut out = Vec::new();
    for run in ids {
        let claim = fs::symlink_metadata(claims_dir.join(&run).join("active")).is_ok();
        let dir = ledgers_dir.join(&run);
        let mut state = RunState {
            run: run.clone(),
            claim,
            ..RunState::default()
        };
        if let Some(replaced) = replaced(runtime, &run) {
            state.replaced = Some(replaced);
        } else if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
            state.abort_marker = fs::symlink_metadata(dir.join("aborted.json")).is_ok();
            let bytes = match crate::fsutil::read_regular(&dir.join("ledger.jsonl")) {
                Ok(bytes) => bytes.unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            let read = af_core::read(&bytes, &run);
            state.damaged = read.error.is_some();
            state.decision = Some(af_core::decide_read(&read));
            state.tail = Some(
                read.ledger
                    .records
                    .last()
                    .map_or_else(String::new, |r| r.kind.clone()),
            );
        } else if !claim {
            continue;
        }
        out.push(state);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(claim: bool, tail: Option<&str>, damaged: bool, marker: bool) -> RunState {
        RunState {
            run: "r".into(),
            claim,
            tail: tail.map(str::to_owned),
            damaged,
            abort_marker: marker,
            decision: None,
            replaced: None,
        }
    }

    #[test]
    fn durable_judgement() {
        assert!(state(false, Some("worker.started"), false, false).active());
        assert!(!state(true, Some("run.aborted"), false, false).active());
        assert!(state(true, Some("run.aborted"), false, false).stale_claim());
        assert!(!state(false, Some("run.done"), false, false).active());
        assert!(state(false, Some("run.created"), true, false).active());
        assert!(!state(false, Some(""), true, true).active());
        assert!(state(true, None, false, false).active());
    }
}
