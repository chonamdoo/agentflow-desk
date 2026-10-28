//! Host session bindings (design §5 binding, §7.1 INV-7(ii), multi r1 U1;
//! §32.9 binding integrity, v2.10.9).
//!
//! A binding `(session, checkout, run, attempt)` is a **projection of the
//! ledger**, recorded by the bind hook under the run's ledger lock as an
//! append line in the controller runtime
//! `<common>/agent-flow/runs/<run>/bindings.jsonl`. That path is controller
//! state (a protected zone), so a worker cannot forge or truncate it; a
//! corrupt line is skipped, never read as "no binding". Ownership is
//! derived from the ledger: a binding is live only while the run's claim
//! exists, its ledger reads clean and has not ended, the latest
//! `attempt.reserved` is the bound attempt (same nonce), the checkout's
//! registration is unchanged, and this session recorded the first binding
//! of that attempt for the checkout. Ownership transfers only by the
//! ledger's attempt rotation (take-over), never by a file edit — no
//! `session_id`, `agent_id` or cwd label moves it (INV-7(iii)).

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use af_core::ledger::Record;
use af_core::record::{AttemptCause, Payload};
use serde::{Deserialize, Serialize};

use crate::repo::{self, Registration};
use crate::snapshot::Snapshot;

pub const SCHEMA: u64 = 1;
pub const LOG: &str = "bindings.jsonl";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub schema: u64,
    pub host: String,
    pub session_id: String,
    pub run: String,
    pub ws: String,
    pub checkout: String,
    pub registration: Registration,
    pub attempt: u64,
    pub nonce_digest: String,
    /// The append order within this run's log (the controller sets it under
    /// the lock); the latest-seq binding of `(run, ws, attempt)` is current.
    pub seq: u64,
    pub bound_at: String,
    pub leader_snapshot: Snapshot,
    /// The host-reported transcript path of the bound session (v2.10.14,
    /// §16.2): host-owned, only read when the attempt's host cost is
    /// confirmed, never copied.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transcript_path: Option<String>,
}

/// The controller-owned binding log of a run.
pub fn log_path(common: &Path, run: &str) -> PathBuf {
    common.join("agent-flow").join("runs").join(run).join(LOG)
}

fn parse(bytes: &[u8]) -> Option<Binding> {
    let binding: Binding = serde_json::from_slice(bytes).ok()?;
    (binding.schema == SCHEMA).then_some(binding)
}

/// Valid binding records of one run, in append order. A missing log is
/// empty; a damaged line is skipped (never read as "no binding").
pub fn read_run(common: &Path, run: &str) -> Vec<Binding> {
    let path = log_path(common, run);
    let Ok(meta) = fs::symlink_metadata(&path) else {
        return Vec::new();
    };
    if !meta.is_file() {
        return Vec::new();
    }
    let Ok(bytes) = fs::read(&path) else {
        return Vec::new();
    };
    bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .filter_map(parse)
        .filter(|b| b.run == run)
        .collect()
}

/// Every binding record of `runs`, in `(run, seq)` order.
pub fn read_all(common: &Path, runs: &[String]) -> Vec<Binding> {
    let mut out: Vec<Binding> = runs.iter().flat_map(|run| read_run(common, run)).collect();
    out.sort_by(|a, b| (&a.run, a.seq).cmp(&(&b.run, b.seq)));
    out
}

fn real_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && !m.file_type().is_symlink() => Ok(()),
        Ok(_) => Err(format!("{} is not a real directory", path.display())),
        Err(e) => Err(format!("{}: {e}", path.display())),
    }
}

/// Append one binding line to the run log (the caller holds the run lock).
/// The run directory already exists (the ledger is there); the write is a
/// single `O_APPEND` call with `O_NOFOLLOW`.
pub fn append(common: &Path, binding: &Binding) -> Result<(), String> {
    let dir = common.join("agent-flow").join("runs").join(&binding.run);
    real_dir(&dir)?;
    let path = dir.join(LOG);
    let mut line = serde_json::to_vec(binding).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let write = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::CLOEXEC).bits() as i32,
            )
            .open(&path)?;
        file.write_all(&line)?;
        file.sync_all()
    })();
    write.map_err(|e| format!("cannot append {}: {e}", path.display()))
}

/// The next seq for `(run, ws)` in `all` (append order under the lock).
pub fn next_seq(all: &[Binding], run: &str) -> u64 {
    all.iter()
        .filter(|b| b.run == run)
        .map(|b| b.seq)
        .max()
        .unwrap_or(0)
        + 1
}

/// The latest `attempt.reserved` of a run.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Latest {
    pub attempt: u64,
    pub nonce_digest: String,
    pub takeover: bool,
}

pub fn latest_attempt(records: &[Record]) -> Latest {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(a) => Some(Latest {
                attempt: a.attempt,
                nonce_digest: af_core::ledger::sha256_hex(a.nonce.as_bytes()),
                takeover: a.cause == AttemptCause::Takeover,
            }),
            _ => None,
        })
        .unwrap_or(Latest {
            attempt: 0,
            nonce_digest: String::new(),
            takeover: false,
        })
}

/// The attempt reserved before the latest one, if any.
pub fn previous_attempt(records: &[Record]) -> Option<u64> {
    records
        .iter()
        .rev()
        .filter_map(|r| match &r.payload {
            Payload::AttemptReserved(a) => Some(a.attempt),
            _ => None,
        })
        .nth(1)
}

/// The owner the latest attempt inherits when it is an automatic rotation
/// (not a take-over): the owner of the attempt it rotated from (INV-7,
/// v2.10.14 PR #25 review — only `--take-over` transfers ownership).
pub fn carried_owner<'a>(
    all: &'a [Binding],
    records: &[Record],
    run: &str,
    ws: &str,
) -> Option<&'a Binding> {
    if latest_attempt(records).takeover {
        return None;
    }
    owner(all, run, ws, previous_attempt(records)?)
}

/// The live `ws.allocated` of `name` in `records` (path), if any.
pub fn allocated_ws(records: &[Record], name: &str) -> Option<String> {
    let mut found = None;
    for record in records {
        match &record.payload {
            Payload::WsAllocated(ws) if ws.ws == name => found = Some(ws.path.clone()),
            Payload::WsReleased(ws) if ws.ws == name => found = None,
            _ => {}
        }
    }
    found
}

/// Every live int ws `(name, path)` of a run.
pub fn live_ws(records: &[Record]) -> Vec<(String, String)> {
    let mut live: Vec<(String, String)> = Vec::new();
    for record in records {
        match &record.payload {
            Payload::WsAllocated(ws) => {
                live.retain(|(n, _)| *n != ws.ws);
                live.push((ws.ws.clone(), ws.path.clone()));
            }
            Payload::WsReleased(ws) => live.retain(|(n, _)| *n != ws.ws),
            _ => {}
        }
    }
    live
}

pub fn ended(records: &[Record]) -> bool {
    records
        .last()
        .is_some_and(|r| r.kind == "run.done" || r.kind == "run.aborted")
}

/// The session that owns `(run, ws)` at `attempt`: the earliest binding
/// recorded for that attempt (the first binder under the lock wins; a later
/// forged line cannot steal it, and ownership of a new attempt belongs to
/// the take-over that reserved it).
pub fn owner<'a>(all: &'a [Binding], run: &str, ws: &str, attempt: u64) -> Option<&'a Binding> {
    all.iter()
        .filter(|b| b.run == run && b.ws == ws && b.attempt == attempt)
        .min_by_key(|b| b.seq)
}

/// Why `binding` is not live (`None` = live). `records` is `None` when the
/// run's ledger is absent or damaged (never read as an empty run). `all` is
/// every binding record of the run (to derive the current owner).
pub fn not_live(
    binding: &Binding,
    records: Option<&[Record]>,
    claim: bool,
    common: &Path,
    all: &[Binding],
) -> Option<String> {
    if !claim {
        return Some(format!("run {} has no claim", binding.run));
    }
    let Some(records) = records else {
        return Some(format!(
            "the ledger of run {} cannot be verified",
            binding.run
        ));
    };
    if ended(records) {
        return Some(format!("run {} has ended", binding.run));
    }
    let latest = latest_attempt(records);
    if latest.attempt != binding.attempt || latest.nonce_digest != binding.nonce_digest {
        return Some(format!(
            "attempt {} of run {} is no longer the latest (now {})",
            binding.attempt, binding.run, latest.attempt
        ));
    }
    match owner(all, &binding.run, &binding.ws, latest.attempt) {
        Some(o) if o.session_id == binding.session_id && o.seq == binding.seq => {}
        _ => return Some(format!("another session owns {}", binding.ws)),
    }
    let Some(path) = allocated_ws(records, &binding.ws) else {
        return Some(format!("{} is no longer allocated", binding.ws));
    };
    if repo::registration(common, Path::new(&path)).as_ref() != Some(&binding.registration) {
        return Some(format!("the registration of {} changed", binding.ws));
    }
    None
}
