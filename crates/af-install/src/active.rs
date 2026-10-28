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
use std::path::Path;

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
}

impl RunState {
    pub fn active(&self) -> bool {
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
        if self.damaged {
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

/// Every run known from claims or ledgers, sorted by id.
pub fn runs(leader: &Path, runtime: &Path) -> io::Result<Vec<RunState>> {
    let claims_dir = leader.join(".agent-flow").join("runs");
    let ledgers_dir = runtime.join("runs");
    let mut ids = entries(&claims_dir)?;
    ids.extend(entries(&ledgers_dir)?);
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
        if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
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
