//! Run selection (design §6 `--run <id>`, `--worktree int-<run>`, M≥2 rule;
//! multi r1 D-M12·T9; #136).
//!
//! A selector is explicit (`--run` with a full UUIDv7, or `--worktree` with
//! the int ws name a run's ledger allocates) or implicit: inside a linked
//! checkout the run whose live `ws.allocated` is that checkout; at the
//! leader the single active run. A name that only *looks* like an int ws
//! never selects a run (no attach by name shape, #136·#129), and two or more
//! active runs at the leader select none.

use std::io;
use std::path::{Path, PathBuf};

use af_core::ledger::Record;
use af_core::record::{Payload, WsKind};

use crate::store::RunDir;

/// One run as the ledger and the claim show it.
#[derive(Clone, Debug)]
pub struct RunView {
    pub run: String,
    pub claim: bool,
    /// The valid records; `None` when the ledger is absent or damaged.
    pub records: Option<Vec<Record>>,
    pub active: bool,
    /// The run's integration ws `(name, path)` (latest allocation, released or not).
    pub ws: Option<(String, PathBuf)>,
    pub ws_live: bool,
}

/// The run's integration ws: `(name, path, live, ws.allocated seq)`.
pub fn integration_ws(records: &[Record]) -> Option<(String, PathBuf, bool, u64)> {
    let mut found: Option<(String, PathBuf, bool, u64)> = None;
    for record in records {
        match &record.payload {
            Payload::WsAllocated(ws) if ws.kind == WsKind::Integration => {
                found = Some((ws.ws.clone(), PathBuf::from(&ws.path), true, record.seq));
            }
            Payload::WsReleased(ws) => {
                if let Some(f) = found.as_mut().filter(|f| f.0 == ws.ws) {
                    f.2 = false;
                }
            }
            _ => {}
        }
    }
    found
}

pub fn ended(records: &[Record]) -> bool {
    records
        .last()
        .is_some_and(|r| matches!(r.payload, Payload::RunDone(_) | Payload::RunAborted(_)))
}

fn canonical(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// Every run known from claims or ledgers.
pub fn all(leader: &Path, common: &Path) -> Vec<RunView> {
    all_inner(leader, common, false)
}

/// Strictly read-only variant of [`all`] that never writes `AF_TEST_FAULT_LOG` (#189 #19).
pub fn all_quiet(leader: &Path, common: &Path) -> Vec<RunView> {
    all_inner(leader, common, true)
}

fn all_inner(leader: &Path, common: &Path, quiet: bool) -> Vec<RunView> {
    let runtime = common.join("agent-flow");
    let states = af_install::active::runs(leader, &runtime).unwrap_or_default();
    states
        .into_iter()
        .map(|state| {
            let read = RunDir::open(common, &state.run)
                .and_then(|d| {
                    if quiet {
                        d.read_ledger_quiet()
                    } else {
                        d.read_ledger()
                    }
                })
                .ok()
                .map(|bytes| af_core::read(&bytes, &state.run));
            // The checkout ↔ run projection reads the valid prefix even of a
            // damaged ledger (its `ws.allocated` still names the checkout);
            // everything else needs a clean ledger (never a shorter run).
            let ws = read
                .as_ref()
                .and_then(|r| integration_ws(&r.ledger.records))
                .map(|(name, path, live, _)| (name, path, live));
            let records = read
                .filter(|read| read.error.is_none())
                .map(|read| read.ledger.records);
            RunView {
                active: state.active(),
                run: state.run,
                claim: state.claim,
                ws_live: ws.as_ref().is_some_and(|w| w.2),
                ws: ws.map(|(n, p, _)| (n, p)),
                records,
            }
        })
        .collect()
}

pub fn is_uuidv7(id: &str) -> bool {
    let bytes = id.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, b)| match i {
            8 | 13 | 18 | 23 => *b == b'-',
            _ => b.is_ascii_digit() || (b'a'..=b'f').contains(b),
        })
        && bytes[14] == b'7'
        && matches!(bytes[19], b'8' | b'9' | b'a' | b'b')
}

pub(crate) fn directory_ids(common: &Path) -> io::Result<Vec<String>> {
    use rustix::fs::{Dir, Mode, OFlags, open, openat};

    let runtime = common.join("agent-flow");
    if let Some(replaced) = af_install::active::replaced_runtime(&runtime) {
        return Err(io::Error::other(format!(
            "{} is not a real directory",
            replaced.path.display()
        )));
    }
    let runs = runtime.join("runs");
    let read_error = |err: io::Error| {
        io::Error::new(err.kind(), format!("cannot read {}: {err}", runs.display()))
    };
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let dir = match open(&runtime, flags, Mode::empty())
        .and_then(|runtime| openat(&runtime, "runs", flags, Mode::empty()))
    {
        Ok(dir) => dir,
        Err(rustix::io::Errno::NOENT) => return Ok(Vec::new()),
        Err(e) => return Err(read_error(e.into())),
    };
    let entries = Dir::read_from(&dir).map_err(|e| read_error(e.into()))?;
    let mut ids = Vec::new();
    for entry in entries {
        let entry = entry.map_err(|e| read_error(e.into()))?;
        if let Ok(name) = entry.file_name().to_str()
            && is_uuidv7(name)
        {
            ids.push(name.to_owned());
        }
    }
    ids.sort_unstable();
    Ok(ids)
}

pub(crate) fn directory_error(error: io::Error) -> serde_json::Value {
    serde_json::json!({"pending": ["runs_dir"], "error": error.to_string()})
}

/// The run whose int ws is named `name` (exactly `int-<run>` of a ledger).
pub fn by_worktree<'a>(runs: &'a [RunView], name: &str) -> Option<&'a RunView> {
    runs.iter()
        .find(|r| r.ws.as_ref().is_some_and(|(ws, _)| ws == name))
}

/// The run whose live int ws is the checkout `top`. A checkout adopted
/// again after its run ended (`start --reuse-existing-worktree`, design
/// §14.1 G24) is named by every run that used it: a run that has not ended
/// wins, else the latest ended one.
pub fn by_checkout<'a>(runs: &'a [RunView], top: &Path) -> Option<&'a RunView> {
    let top = canonical(top);
    let mut on: Vec<&RunView> = runs
        .iter()
        .filter(|r| {
            r.ws_live
                && r.ws
                    .as_ref()
                    .is_some_and(|(_, path)| canonical(path) == top)
        })
        .collect();
    if let Some(open) = on.iter().find(|r| !is_ended(r)) {
        return Some(open);
    }
    on.sort_by(|a, b| a.run.cmp(&b.run));
    on.pop()
}

/// The run that owns the checkout `top` for adoption: one that has not
/// ended (an unreadable ledger counts as not ended — fail closed).
pub fn owner_of_checkout<'a>(runs: &'a [RunView], top: &Path) -> Option<&'a RunView> {
    by_checkout(runs, top).filter(|r| !is_ended(r))
}

fn is_ended(run: &RunView) -> bool {
    run.records.as_deref().is_some_and(ended)
}

pub enum Implicit<'a> {
    One(&'a RunView),
    None,
    Many(Vec<&'a RunView>),
}

/// The implicit selection at `top` (linked = the checkout's run; leader =
/// the single active run).
pub fn implicit<'a>(runs: &'a [RunView], top: &Path, linked: bool) -> Implicit<'a> {
    if linked {
        return by_checkout(runs, top).map_or(Implicit::None, Implicit::One);
    }
    let active: Vec<&RunView> = runs.iter().filter(|r| r.active).collect();
    match active.as_slice() {
        [] => Implicit::None,
        [one] => Implicit::One(one),
        _ => Implicit::Many(active),
    }
}

/// The listing line of a run for the M≥2 refusal.
pub fn listing(runs: &[&RunView]) -> String {
    runs.iter()
        .map(|r| {
            let ws =
                r.ws.as_ref()
                    .map_or_else(|| "-".to_owned(), |(name, _)| name.clone());
            format!("  {}  {ws}  (af status --worktree {ws})", r.run)
        })
        .collect::<Vec<_>>()
        .join("\n")
}
