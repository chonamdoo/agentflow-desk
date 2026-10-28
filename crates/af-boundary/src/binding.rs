//! Host session bindings (design §5 binding, §7.1 INV-7(ii), multi r1 U1).
//!
//! A binding `(session, checkout, run, attempt)` is a *projection* of the
//! ledger the bind hook records in the leader's runtime record directory
//! `.agent-flow/bindings/<key>.json` (`O_EXCL` tmp + rename), published
//! under the run's ledger lock with a per-checkout sequence. It is live
//! only while: the run's claim exists, its ledger reads clean and has not
//! ended, the latest `attempt.reserved` is the bound attempt (same nonce),
//! the checkout's registration identity is unchanged, it has not been
//! superseded by a take-over **and it is the checkout's latest binding**
//! (§5: "이 checkout의 최신 binding이 이 세션", v2.10.8). Nothing else — no `session_id`,
//! `agent_id` or cwd label — makes a binding live (INV-7(iii)).

use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use af_core::ledger::Record;
use af_core::record::{AttemptCause, Payload};
use serde::{Deserialize, Serialize};

use crate::repo::{self, Registration};
use crate::snapshot::Snapshot;

pub const SCHEMA: u64 = 1;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Superseded {
    pub by_attempt: u64,
    pub at: String,
}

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
    /// The publication order of bindings of one `(run, ws)` (lock-serialized).
    pub seq: u64,
    pub bound_at: String,
    pub leader_snapshot: Snapshot,
    pub superseded: Option<Superseded>,
}

pub fn dir(leader: &Path) -> PathBuf {
    leader.join(".agent-flow").join("bindings")
}

/// The file key of a session: no session text reaches a path.
pub fn key(host: &str, session: &str) -> String {
    let digest = af_core::ledger::sha256_hex(format!("{host}\0{session}").as_bytes());
    digest[..32].to_owned()
}

pub fn path(leader: &Path, host: &str, session: &str) -> PathBuf {
    dir(leader).join(format!("{}.json", key(host, session)))
}

#[derive(Debug)]
pub enum Lookup {
    Absent,
    Present(Box<Binding>),
    /// A symlink, a non-regular file, damage or another session's content:
    /// never trusted (the session is unbound), never read as empty.
    Untrusted(String),
}

fn parse(bytes: &[u8]) -> Result<Binding, String> {
    let binding: Binding = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if binding.schema != SCHEMA {
        return Err(format!(
            "binding schema {} is not supported",
            binding.schema
        ));
    }
    Ok(binding)
}

/// `Err` = the directory cannot be read (a judge error, not "unbound").
fn check_dir(leader: &Path) -> io::Result<bool> {
    match fs::symlink_metadata(dir(leader)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
        Ok(meta) if meta.file_type().is_symlink() => Ok(false),
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(io::Error::other("the bindings path is not a directory")),
    }
}

pub fn read(leader: &Path, host: &str, session: &str) -> io::Result<Lookup> {
    if !check_dir(leader)? {
        return Ok(Lookup::Absent);
    }
    let file = path(leader, host, session);
    let meta = match fs::symlink_metadata(&file) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Lookup::Absent),
        Err(e) => return Err(e),
        Ok(meta) => meta,
    };
    if !meta.is_file() {
        return Ok(Lookup::Untrusted(
            "the binding is not a regular file".into(),
        ));
    }
    let bytes = fs::read(&file)?;
    Ok(match parse(&bytes) {
        Ok(b) if b.host == host && b.session_id == session => Lookup::Present(Box::new(b)),
        Ok(_) => Lookup::Untrusted("the binding names another session".into()),
        Err(e) => Lookup::Untrusted(format!("the binding is damaged: {e}")),
    })
}

/// Every trusted binding (untrusted files are skipped).
pub fn read_all(leader: &Path) -> io::Result<Vec<Binding>> {
    if !check_dir(leader)? {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for entry in fs::read_dir(dir(leader))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !name.ends_with(".json") || name.starts_with('.') {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        if let Ok(bytes) = fs::read(entry.path())
            && let Ok(binding) = parse(&bytes)
            && format!("{}.json", key(&binding.host, &binding.session_id)) == name
        {
            out.push(binding);
        }
    }
    out.sort_by(|a, b| (&a.run, &a.session_id).cmp(&(&b.run, &b.session_id)));
    Ok(out)
}

fn real_dir(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(format!("{}: {e}", path.display())),
        Ok(meta) if meta.is_dir() && !meta.file_type().is_symlink() => Ok(true),
        Ok(_) => Err(format!("{} is not a real directory", path.display())),
    }
}

/// Write `binding` (`O_EXCL` tmp + fsync + rename into a real directory).
pub fn write(leader: &Path, binding: &Binding) -> Result<(), String> {
    let agent_flow = leader.join(".agent-flow");
    if !real_dir(&agent_flow)? {
        fs::create_dir(&agent_flow).map_err(|e| format!("{}: {e}", agent_flow.display()))?;
    }
    let directory = dir(leader);
    if !real_dir(&directory)? {
        match fs::create_dir(&directory) {
            Ok(()) => {
                let _ = fs::set_permissions(&directory, fs::Permissions::from_mode(0o700));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                real_dir(&directory)?;
            }
            Err(e) => return Err(format!("{}: {e}", directory.display())),
        }
    }
    let target = path(leader, &binding.host, &binding.session_id);
    let tmp = directory.join(format!(
        ".{}.tmp-{}-{}",
        key(&binding.host, &binding.session_id),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos())
    ));
    let mut bytes = serde_json::to_vec(binding).map_err(|e| e.to_string())?;
    bytes.push(b'\n');
    let result = (|| -> io::Result<()> {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
            .open(&tmp)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        fs::rename(&tmp, &target)
    })();
    if let Err(e) = result {
        let _ = fs::remove_file(&tmp);
        return Err(format!("cannot write {}: {e}", target.display()));
    }
    Ok(())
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

/// Why `binding` is not live (`None` = live). `records` is `None` when the
/// run's ledger is absent or damaged (never read as an empty run).
/// The latest published binding of `(run, ws)` among `all`.
pub fn owner<'a>(all: &'a [Binding], run: &str, ws: &str) -> Option<&'a Binding> {
    all.iter()
        .filter(|b| b.run == run && b.ws == ws)
        .max_by_key(|b| b.seq)
}

pub fn not_live(
    binding: &Binding,
    records: Option<&[Record]>,
    claim: bool,
    common: &Path,
    all: &[Binding],
) -> Option<String> {
    if binding.superseded.is_some() {
        return Some("the binding was superseded by a take-over".into());
    }
    if owner(all, &binding.run, &binding.ws)
        .is_some_and(|o| o.session_id != binding.session_id || o.seq != binding.seq)
    {
        return Some(format!("a later binding owns {}", binding.ws));
    }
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
    let Some(path) = allocated_ws(records, &binding.ws) else {
        return Some(format!("{} is no longer allocated", binding.ws));
    };
    if repo::registration(common, Path::new(&path)).as_ref() != Some(&binding.registration) {
        return Some(format!("the registration of {} changed", binding.ws));
    }
    None
}
