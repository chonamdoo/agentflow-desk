//! `af status --watch` (design §32.x feat/1b-observability 1, G-P19): a
//! read-only follow of one run's ledger.
//!
//! The run is selected exactly as `af status` selects it; after that only the
//! run's `ledger.jsonl` is read. Change is detected with one `fstatat` per
//! tick on the run directory fd — `(dev, ino, size, mtime)` — and the ledger
//! is read only when that changed (an `af` append renames a whole new file
//! over it, so a read always sees a complete file and never races the
//! writer's lock). Nothing is written, locked or created. The output is
//! JSON Lines on stdout, flushed per line, bounded by `--max-events` and
//! `--timeout`; the run's end ends the watch (rc 0).

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use af_core::ledger::Record;
use serde_json::{Value, json};

use crate::lifecycle::{self, Select};
use crate::store::{LedgerStamp, RunDir};
use crate::{events, project, runsel};

pub const MAX_EVENTS_DEFAULT: u64 = 1000;
pub const MAX_EVENTS_CAP: u64 = 100_000;
pub const TIMEOUT_DEFAULT_S: u64 = 3600;
pub const TIMEOUT_CAP_S: u64 = 86_400;
const TICK: Duration = Duration::from_millis(500);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WatchOpts {
    pub events: bool,
    pub after_seq: u64,
    pub max_events: u64,
    pub timeout_s: u64,
}

type Fail = (String, u8);

struct WatchedTail {
    record_count: usize,
    hash: String,
    size: usize,
}

impl WatchedTail {
    fn check_extension(&self, records: &[Record], size: usize) -> Result<(), String> {
        if records.len() < self.record_count || size < self.size {
            return Err("ledger was truncated".to_owned());
        }
        if records[self.record_count - 1].hash != self.hash
            || (records.len() == self.record_count && size != self.size)
        {
            return Err("previous ledger prefix changed".to_owned());
        }
        Ok(())
    }
}

/// The projection line of `records` (`seq`·`hash` = the ledger tail).
pub fn projection(run: &str, records: &[Record]) -> Value {
    let decision = af_core::decide_read(&af_core::Read {
        ledger: af_core::Ledger {
            records: records.to_vec(),
        },
        error: None,
    });
    let ws = runsel::integration_ws(records)
        .map(|(name, ..)| name)
        .unwrap_or_default();
    let tail = records.last();
    json!({
        "watch": "status",
        "run": run,
        "seq": tail.map(|r| r.seq),
        "hash": tail.map(|r| r.hash.clone()),
        "ended": runsel::ended(records),
        // Never the approval token: watch output is easily logged.
        "status": project::status_json(run, &ws, records, &decision, None),
        "waiting_on": project::waiting_on(&decision),
        "last_progress_at": project::last_progress_at(records),
    })
}

/// The projection without the tail fields: what decides whether a line is new.
fn comparable(line: &Value) -> Value {
    let mut out = line.clone();
    if let Some(map) = out.as_object_mut() {
        map.remove("seq");
        map.remove("hash");
    }
    out
}

fn emit(line: &Value) -> io::Result<()> {
    let mut bytes = af_core::ledger::canonical(line);
    bytes.push(b'\n');
    let stdout = io::stdout();
    let mut remaining = bytes.as_slice();
    while !remaining.is_empty() {
        if af_sandbox::supervise::interrupted() {
            return Err(io::ErrorKind::Interrupted.into());
        }
        match rustix::io::write(&stdout, remaining) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(written) => remaining = &remaining[written..],
            Err(rustix::io::Errno::INTR) => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

pub fn run(sel: &Select, opts: &WatchOpts) -> Result<(String, u8), Fail> {
    let w = lifecycle::here()?;
    let views = runsel::all(&w.leader, &w.common);
    let Some(run) = lifecycle::resolve(&w, &views, sel, false)? else {
        return Err((
            "status --watch: no run to follow — pass --run <id>".to_owned(),
            2,
        ));
    };
    lifecycle::refuse_foreign(&w, &views, &run)?;
    if sel.run.is_some() && !views.iter().any(|v| v.run == run) {
        return Err((format!("no such run: {run}"), 2));
    }
    let dir = RunDir::open(&w.common, &run).map_err(|e| (format!("run {run}: {e}"), 2))?;
    let damaged = |why: String| {
        (
            format!(
                "status --watch: the ledger of run {run} does not read ({why}) — `af status --run {run}` names the recovery"
            ),
            2,
        )
    };
    let deadline = Instant::now() + Duration::from_secs(opts.timeout_s);
    let mut seen = None;
    let mut last: Option<Value> = None;
    let mut after = opts.after_seq;
    let mut emitted: u64 = 0;
    let mut tail_seq: u64 = 0;
    loop {
        let stamp = dir.ledger_stamp().map_err(|e| damaged(e.to_string()))?;
        if seen.as_ref() != Some(&stamp) {
            let bytes = dir.read_ledger().map_err(|e| damaged(e.to_string()))?;
            let read = af_core::read(&bytes, &run);
            if let Some(error) = read.error {
                // Replaced between the stat and the read: look again.
                if dir.ledger_stamp().ok() != Some(stamp) {
                    thread::sleep(Duration::from_millis(50));
                    continue;
                }
                return Err(damaged(format!("{error:?}")));
            }
            seen = Some(stamp);
            let records = read.ledger.records;
            let ended = runsel::ended(&records);
            tail_seq = records.last().map_or(0, |r| r.seq);
            if opts.events {
                for event in events::derive(&run, &records) {
                    let seq = event["attributes"]["agent_flow.seq"].as_u64().unwrap_or(0);
                    if seq <= after {
                        continue;
                    }
                    if emitted == opts.max_events {
                        return Err((
                            format!(
                                "status --watch: max events reached at seq {after} — resume with --after-seq {after}"
                            ),
                            1,
                        ));
                    }
                    emit(&event).map_err(|_| (String::new(), 1))?;
                    emitted += 1;
                    after = seq;
                }
            } else {
                let line = projection(&run, &records);
                if last.as_ref() != Some(&comparable(&line)) {
                    emit(&line).map_err(|_| (String::new(), 1))?;
                    emitted += 1;
                    last = Some(comparable(&line));
                }
            }
            if ended {
                return Ok((String::new(), 0));
            }
            if emitted >= opts.max_events {
                let at = tail_seq;
                let tail = if opts.events {
                    format!(" — resume with --after-seq {after}")
                } else {
                    String::new()
                };
                return Err((
                    format!("status --watch: max events reached at seq {at}{tail}"),
                    1,
                ));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            return Err((
                format!(
                    "status --watch: timeout after {}s at seq {tail_seq}",
                    opts.timeout_s
                ),
                1,
            ));
        }
        thread::sleep(TICK.min(deadline - now));
    }
}

struct WatchedGlobalTail {
    last_seq: u64,
    genesis_hash: String,
    tail_hash: String,
    size: usize,
}

impl WatchedGlobalTail {
    fn from_ledger(ledger: &crate::registry::GlobalLedgerValidation) -> Option<Self> {
        let genesis_hash = ledger.genesis_hash()?.to_owned();
        Some(Self {
            last_seq: ledger.last_seq,
            genesis_hash,
            tail_hash: ledger.tail_hash().to_owned(),
            size: ledger.byte_len(),
        })
    }

    fn check_extension(
        &self,
        ledger: &crate::registry::GlobalLedgerValidation,
    ) -> Result<(), &'static str> {
        if ledger.last_seq < self.last_seq {
            return Err("global control ledger was truncated");
        }
        if ledger.genesis_hash() != Some(self.genesis_hash.as_str())
            || ledger.hash_at(self.last_seq) != Some(self.tail_hash.as_str())
            || (ledger.last_seq == self.last_seq && ledger.byte_len() != self.size)
        {
            return Err("global control ledger prefix changed");
        }
        if ledger.byte_len() < self.size {
            return Err("global control ledger was truncated");
        }
        Ok(())
    }
}

struct WatchedRun {
    stamp: LedgerStamp,
    tail: WatchedTail,
    ended: bool,
}

struct GlobalWatchState {
    seen_records: BTreeMap<(String, String), WatchedRun>,
    awaiting_pin: BTreeMap<String, PathBuf>,
    global_tail: Option<WatchedGlobalTail>,
}

impl GlobalWatchState {
    fn new(sr: &Path) -> Result<Self, Fail> {
        let mut awaiting_pin = BTreeMap::new();
        let initial = crate::registry::read_global_control_validated(sr)?;
        let global_tail = initial.as_ref().and_then(WatchedGlobalTail::from_ledger);
        if let Some(ledger) = initial {
            for (id, registration) in crate::registry::resolve_registrations(sr, &ledger.projects) {
                if registration?.is_none() {
                    awaiting_pin.insert(id.clone(), ledger.projects[&id].path.clone());
                }
            }
        }
        Ok(Self {
            seen_records: BTreeMap::new(),
            awaiting_pin,
            global_tail,
        })
    }

    fn poll_once(
        &mut self,
        sr: &Path,
        opts: &WatchOpts,
        emit_counted: &mut impl FnMut(&Value) -> Result<(), Fail>,
    ) -> Result<(), Fail> {
        let ledger = crate::registry::read_global_control_validated(sr)?;
        let Some(ledger) = ledger else {
            if self.global_tail.is_some() {
                return Err((
                    "status --watch: global control ledger was truncated".to_owned(),
                    1,
                ));
            }
            return Ok(());
        };
        if let Some(prev) = &self.global_tail {
            prev.check_extension(&ledger)
                .map_err(|why| (format!("status --watch: {why}"), 1))?;
        }
        let prev_seq = self.global_tail.as_ref().map_or(0, |tail| tail.last_seq);
        let registrations = crate::registry::resolve_registrations(sr, &ledger.projects);
        let changes = ledger.changes.iter().filter(|change| change.seq > prev_seq);
        let last_removals: BTreeMap<_, _> = af_core::sort::btree_map(
            changes
                .clone()
                .filter(|change| change.event == "project.removed")
                .map(|change| (&change.id, change.seq)),
        );
        for change in changes {
            let id = &change.id;
            if let ("project.added", Some(path)) = (change.event, change.path.as_ref()) {
                if registrations
                    .get(id)
                    .is_some_and(|result| matches!(result, Ok(Some(_))))
                    || last_removals.get(id).is_some_and(|seq| *seq > change.seq)
                {
                    self.awaiting_pin.remove(id);
                    emit_counted(&registry_event(id, change.event, Some(path)))?;
                } else {
                    self.awaiting_pin.insert(id.clone(), path.clone());
                }
            } else {
                if let Some(path) = self.awaiting_pin.remove(id) {
                    emit_counted(&registry_event(id, "project.added", Some(&path)))?;
                }
                self.seen_records.retain(|(pid, _), _| pid != id);
                emit_counted(&registry_event(id, change.event, change.path.as_deref()))?;
            }
        }
        self.global_tail = WatchedGlobalTail::from_ledger(&ledger);

        self.seen_records
            .retain(|(id, _), _| !matches!(registrations.get(id), None | Some(Ok(None))));
        for (project_id, registration) in registrations {
            let Some(common) = registration? else {
                continue;
            };
            if let Some(path) = self.awaiting_pin.remove(&project_id) {
                emit_counted(&registry_event(&project_id, "project.added", Some(&path)))?;
            }
            let project = &ledger.projects[&project_id];
            let run_ids = runsel::directory_ids(&common).map_err(|e| {
                project.path_error((format!("status --watch project {project_id}: {e}"), 2))
            })?;
            let present: BTreeSet<&str> =
                af_core::sort::btree_set(run_ids.iter().map(String::as_str));
            if let Some((_, missing_run)) = self
                .seen_records
                .keys()
                .find(|(pid, rid)| pid == &project_id && !present.contains(rid.as_str()))
            {
                return Err((
                    format!(
                        "status --watch project {project_id} run {missing_run}: ledger is missing"
                    ),
                    2,
                ));
            }
            for run_id in run_ids {
                let damaged = |why: String| {
                    project.path_error((
                        format!("status --watch project {project_id} run {run_id}: {why}"),
                        2,
                    ))
                };
                let key = (project_id.clone(), run_id.clone());
                let dir = match RunDir::open(&common, &run_id) {
                    Ok(dir) => dir,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        if self.seen_records.contains_key(&key) {
                            return Err(damaged("ledger is missing".to_owned()));
                        }
                        continue;
                    }
                    Err(e) => return Err(damaged(e.to_string())),
                };
                let Some(stamp) = dir.ledger_stamp().map_err(|e| damaged(e.to_string()))? else {
                    if self.seen_records.contains_key(&key) {
                        return Err(damaged("ledger is missing".to_owned()));
                    }
                    continue;
                };
                let previous = self.seen_records.get(&key);
                if previous.is_some_and(|watch| watch.stamp == stamp) {
                    continue;
                }
                crate::seams::fault("watch.ledger_read")?;
                let bytes = dir
                    .read_ledger_quiet()
                    .map_err(|e| damaged(e.to_string()))?;
                if dir.ledger_stamp().map_err(|e| damaged(e.to_string()))? != Some(stamp) {
                    continue;
                }
                let read = af_core::read(&bytes, &run_id);
                if let Some(error) = read.error {
                    return Err(damaged(format!("ledger does not read ({error:?})")));
                }
                let records = read.ledger.records;
                let previous = previous.map(|watched| &watched.tail);
                if let Some(previous) = previous {
                    previous
                        .check_extension(&records, bytes.len())
                        .map_err(damaged)?;
                }
                let Some(tail) = records.last() else {
                    return Err(damaged("ledger is empty".to_owned()));
                };
                let last_seq = previous.map_or(opts.after_seq, |previous| {
                    opts.after_seq.max(records[previous.record_count - 1].seq)
                });
                self.seen_records.insert(
                    key,
                    WatchedRun {
                        stamp,
                        tail: WatchedTail {
                            record_count: records.len(),
                            hash: tail.hash.clone(),
                            size: bytes.len(),
                        },
                        ended: runsel::ended(&records),
                    },
                );
                if tail.seq <= last_seq {
                    continue;
                }
                if opts.events {
                    for mut event in events::derive(&run_id, &records) {
                        if event["attributes"]["agent_flow.seq"].as_u64().unwrap_or(0) > last_seq {
                            event["project"] = json!(project_id);
                            emit_counted(&event)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }
}

fn registry_event(project_id: &str, event: &str, path: Option<&Path>) -> Value {
    let mut event = json!({"project": project_id, "event": event});
    if let Some(path) = path.and_then(crate::registry::public_registry_path) {
        event["path"] = json!(path);
    }
    event
}

fn watch_stdout_closed() -> bool {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};

    let stdout = io::stdout();
    let mut fds = [PollFd::new(&stdout, PollFlags::OUT)];
    poll(&mut fds, Some(&Timespec::default())).is_ok_and(|ready| {
        ready != 0 && fds[0].revents().intersects(PollFlags::ERR | PollFlags::HUP)
    })
}

pub fn run_all(opts: &WatchOpts) -> Result<(String, u8), Fail> {
    use af_sandbox::supervise::interrupt_handlers;

    interrupt_handlers(true);
    let result = run_all_until_closed(opts);
    interrupt_handlers(false);
    result
}

fn run_all_until_closed(opts: &WatchOpts) -> Result<(String, u8), Fail> {
    use af_sandbox::supervise::interrupted;

    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let deadline = Instant::now() + Duration::from_secs(opts.timeout_s);
    let max_events = || ("status --watch: max events reached".to_owned(), 1);
    let mut emitted = 0;
    if interrupted() || watch_stdout_closed() {
        return Ok((String::new(), 0));
    }
    let mut state = GlobalWatchState::new(&sr)?;

    while !interrupted() && !watch_stdout_closed() {
        let mut output_closed = false;
        let result = state.poll_once(&sr, opts, &mut |event| {
            if interrupted() {
                return Err((String::new(), 1));
            }
            if emitted >= opts.max_events {
                return Err(max_events());
            }
            if let Err(error) = emit(event) {
                output_closed = error.kind() == io::ErrorKind::BrokenPipe;
                return Err((error.to_string(), 1));
            }
            emitted += 1;
            Ok(())
        });
        if interrupted() || output_closed {
            break;
        }
        result?;
        if !state.seen_records.is_empty() && state.seen_records.values().all(|run| run.ended) {
            break;
        }
        if emitted >= opts.max_events {
            return Err(max_events());
        }

        let now = Instant::now();
        if now >= deadline {
            return Err((
                format!("status --watch: timeout after {}s", opts.timeout_s),
                1,
            ));
        }
        thread::sleep(Duration::from_millis(100).min(deadline - now));
    }
    Ok((String::new(), 0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_valid_shorter_run_ledger_is_still_a_truncation() {
        let bytes = include_bytes!(
            "../../../tests/fixtures/harness/known_gap_supervisor_crash.ledger.jsonl"
        );
        let run = "01a1dcbe-1912-7b48-862d-19996bdc1a78";
        let read = af_core::read(bytes, run);
        assert!(read.error.is_none(), "{:?}", read.error);
        let records = read.ledger.records;
        let tail = WatchedTail {
            record_count: records.len(),
            hash: records.last().unwrap().hash.clone(),
            size: bytes.len(),
        };
        assert!(tail.check_extension(&records, bytes.len()).is_ok());
        let size = bytes[..bytes.len() - 1]
            .iter()
            .rposition(|byte| *byte == b'\n')
            .unwrap()
            + 1;
        let shortened = af_core::read(&bytes[..size], run);
        assert!(shortened.error.is_none(), "{:?}", shortened.error);
        assert_eq!(
            tail.check_extension(&shortened.ledger.records, size)
                .unwrap_err(),
            "ledger was truncated"
        );

        let mut rewritten = records;
        rewritten.last_mut().unwrap().hash = af_core::ledger::GENESIS.to_owned();
        assert_eq!(
            tail.check_extension(&rewritten, bytes.len()).unwrap_err(),
            "previous ledger prefix changed"
        );
    }

    #[test]
    fn watch_options_parse_only_with_watch_and_inside_their_bounds() {
        let parse = |args: &[&str]| lifecycle::parse_status(args);
        let plain = parse(&["--watch"]).unwrap().watch.unwrap();
        assert_eq!(
            plain,
            WatchOpts {
                events: false,
                after_seq: 0,
                max_events: MAX_EVENTS_DEFAULT,
                timeout_s: TIMEOUT_DEFAULT_S
            }
        );
        let full = parse(&[
            "--timeout",
            "5",
            "--events",
            "--watch",
            "--after-seq",
            "7",
            "--max-events",
            "2",
        ])
        .unwrap()
        .watch
        .unwrap();
        assert_eq!(
            (full.events, full.after_seq, full.max_events, full.timeout_s),
            (true, 7, 2, 5)
        );
        assert!(parse(&[]).unwrap().watch.is_none());
        for bad in [
            &["--events"][..],
            &["--timeout", "5"],
            &["--max-events", "1"],
            &["--watch", "--after-seq", "1"],
            &["--watch", "--timeout", "0"],
            &["--watch", "--timeout", "86401"],
            &["--watch", "--max-events", "0"],
            &["--watch", "--max-events", "100001"],
            &["--watch", "--watch"],
            &["--watch", "--events", "--events"],
            &["--watch", "--timeout", "+5"],
            &["--watch", "--timeout"],
        ] {
            assert!(parse(bad).is_none(), "{bad:?}");
        }
    }

    #[test]
    fn the_comparable_projection_ignores_only_the_tail() {
        let a = json!({"watch": "status", "seq": 1, "hash": "a", "ended": false});
        let b = json!({"watch": "status", "seq": 2, "hash": "b", "ended": false});
        let c = json!({"watch": "status", "seq": 2, "hash": "b", "ended": true});
        assert_eq!(comparable(&a), comparable(&b));
        assert_ne!(comparable(&b), comparable(&c));
    }

    #[test]
    fn global_watch_delivers_add_and_remove_in_one_poll() {
        let root = std::env::temp_dir().join(format!("af-watch-changes-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let mut state = GlobalWatchState::new(&root).unwrap();
        let id = "0123456789ab";
        let path = root.join("repo");
        let legacy_id = "abcdef012345";
        let legacy_path = root.join("APP_TOKEN=synthetic-fixture-only");
        let other = std::fs::canonicalize(&root).unwrap().join("other");
        let common = other.join(".git");
        std::fs::create_dir_all(common.join("objects")).unwrap();
        std::fs::create_dir_all(common.join("agent-flow")).unwrap();
        std::fs::write(common.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        let other_id = crate::registry::project_id(&common).unwrap();
        std::fs::write(
            common.join("agent-flow/project.json"),
            json!({
                "schema": 1, "id": other_id, "state_root": root,
            })
            .to_string(),
        )
        .unwrap();
        let mut prev = af_core::ledger::GENESIS.to_owned();
        let mut bytes = Vec::new();
        for (index, (kind, payload)) in [
            ("control.created", json!({"schema": 1, "scope": "global"})),
            ("project.added", json!({"id": id, "path": path, "by": "ci"})),
            (
                "project.added",
                json!({"id": other_id, "path": other, "by": "ci"}),
            ),
            (
                "project.removed",
                json!({"id": id, "path": path, "by": "ci"}),
            ),
            (
                "project.added",
                json!({"id": legacy_id, "path": legacy_path, "by": "ci"}),
            ),
            ("project.removed", json!({"id": legacy_id, "by": "ci"})),
        ]
        .into_iter()
        .enumerate()
        {
            let mut record = json!({
                "seq": index + 1,
                "ts": "2026-11-23T00:00:00Z",
                "type": kind,
                "prev_hash": prev,
                "payload": payload,
            });
            prev = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&record));
            record["hash"] = json!(prev);
            bytes.extend(af_core::ledger::canonical(&record));
            bytes.push(b'\n');
        }
        std::fs::write(root.join("control.jsonl"), bytes).unwrap();
        let opts = lifecycle::parse_status(&["--all", "--watch", "--events"])
            .unwrap()
            .watch
            .unwrap();
        let mut events = Vec::new();
        state
            .poll_once(&root, &opts, &mut |event| {
                events.push(event.clone());
                Ok(())
            })
            .unwrap();
        assert_eq!(
            events,
            [
                json!({"project": id, "event": "project.added", "path": path}),
                json!({"project": other_id, "event": "project.added", "path": other}),
                json!({"project": id, "event": "project.removed", "path": path}),
                json!({"project": legacy_id, "event": "project.added"}),
                json!({"project": legacy_id, "event": "project.removed"}),
            ]
        );
        state
            .poll_once(&root, &opts, &mut |event| panic!("{event}"))
            .unwrap();
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn global_watch_detects_missing_run_dir_and_replaced_global_chain() {
        let base_raw = std::env::temp_dir().join(format!("af-watch-all-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base_raw);
        std::fs::create_dir_all(base_raw.join("repo/.git/objects")).unwrap();
        std::fs::write(base_raw.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::create_dir_all(base_raw.join("sr")).unwrap();
        let base = std::fs::canonicalize(&base_raw).unwrap();
        let leader = base.join("repo");
        let common = leader.join(".git");
        let sr = base.join("sr");
        let id = crate::registry::project_id(&common).unwrap();

        std::fs::create_dir_all(common.join("agent-flow/runs")).unwrap();
        std::fs::write(
            common.join("agent-flow/project.json"),
            json!({"schema": 1, "id": id, "state_root": sr}).to_string(),
        )
        .unwrap();

        let seal = |mut rec: Value| -> Value {
            let h = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&rec));
            rec["hash"] = json!(h);
            rec
        };
        let write_chain = |ts: &str, pid: &str, ppath: &Path| {
            let g = seal(json!({
                "seq": 1,
                "ts": ts,
                "type": "control.created",
                "prev_hash": af_core::ledger::GENESIS,
                "payload": {"schema": 1, "scope": "global"}
            }));
            let add = seal(json!({
                "seq": 2,
                "ts": ts,
                "type": "project.added",
                "prev_hash": g["hash"],
                "payload": {"id": pid, "path": ppath, "by": "ci"}
            }));
            std::fs::write(sr.join("control.jsonl"), format!("{g}\n{add}\n")).unwrap();
        };
        write_chain("2026-11-23T00:00:00Z", &id, &leader);

        let run_id = "01a1dcbe-1912-7b48-862d-19996bdc1a78";
        let run_dir = common.join("agent-flow/runs").join(run_id);
        std::fs::create_dir_all(&run_dir).unwrap();
        let ledger_bytes = include_bytes!(
            "../../../tests/fixtures/harness/known_gap_supervisor_crash.ledger.jsonl"
        );
        std::fs::write(run_dir.join("ledger.jsonl"), ledger_bytes).unwrap();

        let opts = WatchOpts {
            events: true,
            after_seq: 0,
            max_events: 1000,
            timeout_s: 10,
        };
        let mut state = GlobalWatchState::new(&sr).unwrap();
        let mut emitted = Vec::new();
        state
            .poll_once(&sr, &opts, &mut |v| {
                emitted.push(v.clone());
                Ok(())
            })
            .unwrap();
        assert!(!emitted.is_empty());

        std::fs::remove_dir_all(&run_dir).unwrap();
        let err = state.poll_once(&sr, &opts, &mut |_| Ok(())).unwrap_err();
        assert_eq!(err.1, 2);
        assert!(err.0.contains("ledger is missing"), "{err:?}");
        assert!(err.0.contains(run_id), "{err:?}");

        std::fs::create_dir_all(&run_dir).unwrap();
        std::fs::write(run_dir.join("ledger.jsonl"), ledger_bytes).unwrap();
        let mut state2 = GlobalWatchState::new(&sr).unwrap();
        state2.poll_once(&sr, &opts, &mut |_| Ok(())).unwrap();

        write_chain("2026-11-23T00:00:09Z", "fedcba987654", &base.join("other"));
        let err = state2.poll_once(&sr, &opts, &mut |_| Ok(())).unwrap_err();
        assert_eq!(err.1, 1);
        assert!(
            err.0.contains("global control ledger prefix changed"),
            "{err:?}"
        );

        write_chain("2026-11-23T00:00:10Z", "0123456789ab", Path::new("/a"));
        let err = state2.poll_once(&sr, &opts, &mut |_| Ok(())).unwrap_err();
        assert_eq!(err.1, 1);
        assert!(
            err.0.contains("global control ledger prefix changed"),
            "{err:?}"
        );

        let line1 = std::fs::read_to_string(sr.join("control.jsonl"))
            .unwrap()
            .lines()
            .next()
            .unwrap()
            .to_owned()
            + "\n";
        std::fs::write(sr.join("control.jsonl"), line1).unwrap();
        let err = state2.poll_once(&sr, &opts, &mut |_| Ok(())).unwrap_err();
        assert_eq!(err.1, 1);
        assert!(
            err.0.contains("global control ledger was truncated"),
            "{err:?}"
        );

        std::fs::remove_dir_all(&base).unwrap();
    }
}
