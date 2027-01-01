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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<OwnerProcess>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub succeeds: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct OwnerProcess {
    pub pid: u32,
    pub start_time: u64,
    pub boot: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid_ns: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerLiveness {
    Running,
    Gone,
    Unknown,
}

/// The controller-owned binding log of a run.
pub fn log_path(common: &Path, run: &str) -> PathBuf {
    common.join("agent-flow").join("runs").join(run).join(LOG)
}

fn parse(bytes: &[u8]) -> Option<Binding> {
    let binding: Binding = serde_json::from_slice(bytes).ok()?;
    (binding.schema == SCHEMA).then_some(binding)
}

/// Outcome of reading a run's binding log without silently conflating I/O errors with missing data.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ReadRunReport {
    pub bindings: Vec<Binding>,
    pub io_error: bool,
    pub corrupt_lines: usize,
    pub total_lines: usize,
}

/// Read a run's binding log, tracking I/O failures, parse errors, and line counts separately.
pub fn read_run_report(common: &Path, run: &str) -> ReadRunReport {
    let path = log_path(common, run);
    let meta = match fs::symlink_metadata(&path) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return ReadRunReport::default(),
        Err(_) => {
            return ReadRunReport {
                io_error: true,
                ..ReadRunReport::default()
            };
        }
    };
    if !meta.is_file() {
        return ReadRunReport {
            io_error: true,
            ..ReadRunReport::default()
        };
    }
    let Ok(bytes) = fs::read(&path) else {
        return ReadRunReport {
            io_error: true,
            ..ReadRunReport::default()
        };
    };
    let mut bindings = Vec::new();
    let mut corrupt_lines = 0;
    let mut total_lines = 0;
    for line in bytes.split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
        total_lines += 1;
        match parse(line) {
            Some(b) if b.run == run => bindings.push(b),
            Some(_) => {}
            None => corrupt_lines += 1,
        }
    }
    ReadRunReport {
        bindings,
        io_error: false,
        corrupt_lines,
        total_lines,
    }
}

/// Valid binding records of one run, in append order. A missing log is
/// empty; a damaged line is skipped (never read as "no binding").
pub fn read_run(common: &Path, run: &str) -> Vec<Binding> {
    read_run_report(common, run).bindings
}

/// Every binding record of `runs`, in `(run, seq)` order.
pub fn read_all(common: &Path, runs: &[String]) -> Vec<Binding> {
    let mut out: Vec<Binding> = runs.iter().flat_map(|run| read_run(common, run)).collect();
    af_core::sort::by(&mut out, &mut |a, b| (&a.run, a.seq).cmp(&(&b.run, b.seq)));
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

/// The task of the `attempt.reserved` whose nonce a binding names.
pub fn task_of(records: &[Record], nonce_digest: &str) -> Option<String> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a)
            if af_core::ledger::sha256_hex(a.nonce.as_bytes()) == nonce_digest =>
        {
            Some(a.task.clone())
        }
        _ => None,
    })
}

/// The latest `attempt.reserved` of one task.
pub fn latest_of_task(records: &[Record], task: &str) -> Latest {
    records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::AttemptReserved(a) if a.task == task => Some(Latest {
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

/// The latest attempt of the binding's own task (unit brief P1, A-8·C-7·
/// G-1): attempts are reserved per task, so a reservation for another task
/// never supersedes this binding; only a newer attempt of its task does. A
/// binding whose nonce names no reservation is judged against the run's
/// latest (it is then never live).
pub fn latest_for(records: &[Record], binding: &Binding) -> Latest {
    match task_of(records, &binding.nonce_digest) {
        Some(task) => latest_of_task(records, &task),
        None => latest_attempt(records),
    }
}

/// The latest attempt of the run's session task
/// ([`af_core::next::session_task`]): the attempt a binding of the run's
/// integration workspace belongs to. In a graph with a fan_out a slice's
/// reservation (another task) never changes it (proposal orchestrate-mode
/// §3, unit brief O9); in every other graph it is the run's latest attempt.
pub fn session_latest(records: &[Record]) -> Latest {
    match af_core::next::session_task(records) {
        Some(task) => latest_of_task(records, task),
        None => latest_attempt(records),
    }
}

/// The session task's attempt reserved before its latest one, if any.
pub fn previous_attempt(records: &[Record]) -> Option<u64> {
    let task = af_core::next::session_task(records)?;
    records
        .iter()
        .rev()
        .filter_map(|r| match &r.payload {
            Payload::AttemptReserved(a) if a.task == task => Some(a.attempt),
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
    if session_latest(records).takeover {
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
/// the take-over that reserved it), followed through the lines that name the
/// owner they succeed.
pub fn owner<'a>(all: &'a [Binding], run: &str, ws: &str, attempt: u64) -> Option<&'a Binding> {
    owners(all, run, ws, attempt).pop()
}

pub fn owners<'a>(all: &'a [Binding], run: &str, ws: &str, attempt: u64) -> Vec<&'a Binding> {
    let mine: Vec<&Binding> = all
        .iter()
        .filter(|b| b.run == run && b.ws == ws && b.attempt == attempt)
        .collect();
    let mut next = mine.iter().copied().min_by_key(|b| b.seq);
    let mut chain = Vec::new();
    while let Some(current) = next {
        chain.push(current);
        next = mine
            .iter()
            .copied()
            .filter(|b| {
                current.process.is_some() && b.seq > current.seq && b.succeeds == Some(current.seq)
            })
            .min_by_key(|b| b.seq);
    }
    chain
}

pub fn first_ws(all: &[Binding], run: &str, attempt: u64) -> Option<String> {
    all.iter()
        .filter(|b| b.run == run && b.attempt == attempt)
        .min_by_key(|b| b.seq)
        .map(|b| b.ws.clone())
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
    let latest = latest_for(records, binding);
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

#[cfg(test)]
mod tests {
    //! Unit brief P1 (A-8, C-7, G-1): attempts are reserved per task. A
    //! reservation for another task never kills or replaces the live binding
    //! of this one; only a newer attempt of the binding's own task does.
    use super::*;
    use crate::snapshot::Snapshot;
    use serde_json::{Map, Value, json};

    const RUN: &str = "0192f3a4-5b6c-7000-8000-000000000009";

    fn rec(
        kind: &str,
        payload: Value,
        task: Option<&str>,
        attempt: Option<u64>,
    ) -> Map<String, Value> {
        let mut r = json!({"ts": "t", "type": kind, "run": RUN, "schema": 1,
                           "actor": {"kind": "controller"}, "payload": payload});
        if let Some(t) = task {
            r["task"] = json!(t);
        }
        if let Some(a) = attempt {
            r["attempt"] = json!(a);
        }
        r.as_object().cloned().unwrap()
    }

    fn records(extra: &[Map<String, Value>]) -> Vec<Record> {
        let created = rec(
            "run.created",
            json!({"kit_version": "x", "render_format": "r", "pricing_digest": "d",
                   "prompt_protocol_digest": "d", "providers": [],
                   "host_compat": {"host": "claude", "registered": true, "roles": []},
                   "enforcement": "none", "integration_base_oid": "a", "cost": {"coverage": "c"},
                   "security_digest": "S"}),
            None,
            None,
        );
        let mut bytes = af_core::ledger::seal_genesis(RUN, created).unwrap();
        for r in extra {
            let line = af_core::seal_next(&bytes, RUN, r.clone()).unwrap();
            bytes.extend_from_slice(&line);
        }
        let read = af_core::read(&bytes, RUN);
        assert!(read.error.is_none(), "{:?}", read.error);
        read.ledger.records
    }

    fn reserve(task: &str, attempt: u64, nonce: &str) -> Map<String, Value> {
        rec(
            "attempt.reserved",
            json!({"task": task, "attempt": attempt, "nonce": nonce, "cause": "initial"}),
            Some(task),
            Some(attempt),
        )
    }

    /// A registered linked checkout `<root>/<name>` of `<root>/common`.
    fn checkout(root: &Path, name: &str) -> (PathBuf, Registration) {
        let common = root.join("common");
        let entry = common.join("worktrees").join(name);
        fs::create_dir_all(&entry).unwrap();
        let path = root.join(name);
        fs::create_dir_all(&path).unwrap();
        fs::write(path.join(".git"), format!("gitdir: {}\n", entry.display())).unwrap();
        fs::write(
            entry.join("gitdir"),
            format!("{}\n", path.join(".git").display()),
        )
        .unwrap();
        let reg = repo::registration(&common, &path).expect("registered");
        (path, reg)
    }

    fn bind(
        session: &str,
        ws: &str,
        path: &Path,
        reg: &Registration,
        attempt: u64,
        nonce: &str,
        seq: u64,
    ) -> Binding {
        Binding {
            schema: SCHEMA,
            host: "claude".into(),
            session_id: session.into(),
            run: RUN.into(),
            ws: ws.into(),
            checkout: path.display().to_string(),
            registration: reg.clone(),
            attempt,
            nonce_digest: af_core::ledger::sha256_hex(nonce.as_bytes()),
            seq,
            bound_at: "t".into(),
            leader_snapshot: Snapshot {
                format: 1,
                head: None,
                reflog_len: 0,
                status: None,
                security: String::new(),
                surface: std::collections::BTreeMap::new(),
                failure: None,
                raw_status: Default::default(),
            },
            transcript_path: None,
            process: None,
            succeeds: None,
        }
    }

    #[test]
    fn a_reservation_for_another_task_keeps_the_live_binding_of_this_task() {
        let root = std::env::temp_dir().join(format!("af-binding-p1-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (ws1, reg1) = checkout(&root, "ws1");
        let (ws2, reg2) = checkout(&root, "ws2");
        let common = root.join("common");
        let allocated = |ws: &str, path: &Path| {
            rec(
                "ws.allocated",
                json!({"ws": ws, "kind": "task", "path": path.display().to_string(),
                       "branch": format!("refs/heads/{ws}"), "base_oid": "a"}),
                None,
                None,
            )
        };
        let base = vec![allocated("ws1", &ws1), allocated("ws2", &ws2)];
        let s1 = bind("S1", "ws1", &ws1, &reg1, 1, "n-t1-1", 1);
        let s2 = bind("S2", "ws2", &ws2, &reg2, 1, "n-t2-1", 2);

        // t1 reserved and S1 bound to ws1: live.
        let r1 = records(&[base.clone(), vec![reserve("t1", 1, "n-t1-1")]].concat());
        assert_eq!(
            not_live(&s1, Some(&r1), true, &common, std::slice::from_ref(&s1)),
            None
        );

        // t2 reserved (its own attempt 1): S1 stays live, S2 is live.
        let r2 = records(
            &[
                base.clone(),
                vec![reserve("t1", 1, "n-t1-1"), reserve("t2", 1, "n-t2-1")],
            ]
            .concat(),
        );
        let all = [s1.clone(), s2.clone()];
        assert_eq!(
            not_live(&s1, Some(&r2), true, &common, &all),
            None,
            "t2's reservation killed t1's binding"
        );
        assert_eq!(not_live(&s2, Some(&r2), true, &common, &all), None);

        // t1 rotates to attempt 2 (its owner carried): t2's binding stays live,
        // the carried S1 binding is live and the superseded t1 attempt is not.
        let r3 = records(
            &[
                base.clone(),
                vec![
                    reserve("t1", 1, "n-t1-1"),
                    reserve("t2", 1, "n-t2-1"),
                    reserve("t1", 2, "n-t1-2"),
                ],
            ]
            .concat(),
        );
        let s1b = bind("S1", "ws1", &ws1, &reg1, 2, "n-t1-2", 3);
        let all = [s1.clone(), s2.clone(), s1b.clone()];
        assert_eq!(
            not_live(&s2, Some(&r3), true, &common, &all),
            None,
            "t1's retry killed t2's binding"
        );
        assert_eq!(not_live(&s1b, Some(&r3), true, &common, &all), None);
        assert!(not_live(&s1, Some(&r3), true, &common, &all).is_some());

        // A forged binding naming t2's attempt number with t1's nonce owns nothing.
        let forged = bind("S3", "ws2", &ws2, &reg2, 1, "n-t1-1", 4);
        assert!(
            not_live(
                &forged,
                Some(&r3),
                true,
                &common,
                &[s2.clone(), forged.clone()]
            )
            .is_some()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ownership_follows_only_the_line_that_succeeds_an_owner_with_a_recorded_process() {
        let root = std::env::temp_dir().join(format!("af-binding-chain-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (path, reg) = checkout(&root, "ws1");
        let process = OwnerProcess {
            pid: 7,
            start_time: 9,
            boot: "b".into(),
            pid_ns: None,
        };
        let line = |session: &str, seq: u64, succeeds: Option<u64>, known: bool| Binding {
            process: known.then(|| process.clone()),
            succeeds,
            ..bind(session, "ws1", &path, &reg, 1, "n", seq)
        };
        let sessions = |all: &[Binding]| -> Vec<String> {
            owners(all, RUN, "ws1", 1)
                .iter()
                .map(|b| b.session_id.clone())
                .collect()
        };
        let first = line("S1", 1, None, true);
        let plain = line("S2", 2, None, true);
        let next = line("S3", 3, Some(1), true);
        let late = line("S4", 4, Some(1), true);
        let last = line("S5", 5, Some(3), true);
        assert_eq!(sessions(&[first.clone(), plain]), ["S1"]);
        assert_eq!(
            sessions(&[first, next.clone(), late, last]),
            ["S1", "S3", "S5"]
        );
        assert_eq!(sessions(&[line("S1", 1, None, false), next]), ["S1"]);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn the_session_attempt_is_its_own_tasks_latest_and_a_slice_never_supersedes_it() {
        // orchestrate@1 (unit brief O9): `start` reserves `_run` 1, the fan-out
        // reserves the slices, a retry rotates one of them.
        let digest = |n: &str| af_core::ledger::sha256_hex(n.as_bytes());
        let slices = [
            reserve("_run", 1, "n-run-1"),
            reserve("a1", 1, "n-a1-1"),
            reserve("b1", 1, "n-b1-1"),
            reserve("a1", 2, "n-a1-2"),
        ];
        let r = records(&slices);
        assert_eq!(
            latest_attempt(&r).attempt,
            2,
            "the run-wide latest is a slice's"
        );
        let latest = session_latest(&r);
        assert_eq!(
            (latest.attempt, latest.nonce_digest),
            (1, digest("n-run-1"))
        );
        assert_eq!(previous_attempt(&r), None);
        // The survey's rework rotates the session's own attempt: its previous
        // one carries the owner, never a slice's attempt of the same number.
        let r2 = records(&[slices.to_vec(), vec![reserve("_run", 2, "n-run-2")]].concat());
        let latest = session_latest(&r2);
        assert_eq!(
            (latest.attempt, latest.nonce_digest),
            (2, digest("n-run-2"))
        );
        assert_eq!(previous_attempt(&r2), Some(1));
        let root = std::env::temp_dir().join(format!("af-binding-o9-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let (ws, reg) = checkout(&root, "int-x");
        let owner_binding = bind("LEAD", "int-x", &ws, &reg, 1, "n-run-1", 1);
        let carried = carried_owner(std::slice::from_ref(&owner_binding), &r2, RUN, "int-x");
        assert_eq!(carried.map(|b| b.session_id.as_str()), Some("LEAD"));
        // One task (every graph without a fan_out): the session's attempt is the
        // run's latest, as before.
        let r3 = records(&[reserve("t1", 1, "n1"), reserve("t1", 2, "n2")]);
        assert_eq!(session_latest(&r3), latest_attempt(&r3));
        assert_eq!(previous_attempt(&r3), Some(1));
        let _ = fs::remove_dir_all(&root);
    }
}
