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

use std::io::{self, Write};
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

use af_core::ledger::Record;
use serde_json::{Value, json};

use crate::lifecycle::{self, Select};
use crate::store::RunDir;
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

fn emit(line: &Value) -> Result<(), Fail> {
    let mut bytes = af_core::ledger::canonical(line);
    bytes.push(b'\n');
    let mut out = io::stdout().lock();
    out.write_all(&bytes)
        .and_then(|()| out.flush())
        .map_err(|_| (String::new(), 1))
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
                    emit(&event)?;
                    emitted += 1;
                    after = seq;
                }
            } else {
                let line = projection(&run, &records);
                if last.as_ref() != Some(&comparable(&line)) {
                    emit(&line)?;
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

pub fn run_all(opts: &WatchOpts) -> Result<(String, u8), Fail> {
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let deadline = Instant::now() + Duration::from_secs(opts.timeout_s);
    let mut emitted: u64 = 0;
    let mut seen_records: std::collections::BTreeMap<(String, String), u64> =
        std::collections::BTreeMap::new();
    let mut known_projects: std::collections::BTreeMap<String, PathBuf> =
        std::collections::BTreeMap::new();
    let mut global_ctl_last_seq: u64 = 0;

    let global_ctl_path = sr.join(crate::registry::GLOBAL_CONTROL_LEDGER);
    if let Ok(bytes) = std::fs::read(&global_ctl_path) {
        if let Ok(text) = std::str::from_utf8(&bytes) {
            for line in text.split('\n') {
                if line.is_empty() {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(line) {
                    let seq = val.get("seq").and_then(Value::as_u64).unwrap_or(0);
                    if seq > global_ctl_last_seq {
                        global_ctl_last_seq = seq;
                    }
                    if let Some(t) = val.get("type").and_then(Value::as_str) {
                        if t == "project.added" {
                            if let Some(id) = val["payload"]["id"].as_str() {
                                if let Some(p) = val["payload"]["path"].as_str() {
                                    known_projects.insert(id.to_string(), PathBuf::from(p));
                                }
                            }
                        } else if t == "project.removed" {
                            if let Some(id) = val["payload"]["id"].as_str() {
                                known_projects.remove(id);
                            }
                        }
                    }
                }
            }
        }
    }

    loop {
        if let Ok(bytes) = std::fs::read(&global_ctl_path) {
            if let Ok(text) = std::str::from_utf8(&bytes) {
                for line in text.split('\n') {
                    if line.is_empty() {
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<Value>(line) {
                        let seq = val.get("seq").and_then(Value::as_u64).unwrap_or(0);
                        if seq > global_ctl_last_seq {
                            global_ctl_last_seq = seq;
                            if let Some(t) = val.get("type").and_then(Value::as_str) {
                                if t == "project.added" {
                                    if let Some(id) = val["payload"]["id"].as_str() {
                                        let p = val["payload"]["path"].as_str().unwrap_or("");
                                        known_projects.insert(id.to_string(), PathBuf::from(p));
                                        let evt = json!({
                                            "project": id,
                                            "event": "project.added",
                                            "path": p,
                                        });
                                        emit(&evt)?;
                                        emitted += 1;
                                        if emitted >= opts.max_events {
                                            return Err((
                                                format!("status --watch: max events reached"),
                                                1,
                                            ));
                                        }
                                    }
                                } else if t == "project.removed" {
                                    if let Some(id) = val["payload"]["id"].as_str() {
                                        let p = val["payload"]["path"].as_str().unwrap_or("");
                                        known_projects.remove(id);
                                        let evt = json!({
                                            "project": id,
                                            "event": "project.removed",
                                            "path": p,
                                        });
                                        emit(&evt)?;
                                        emitted += 1;
                                        if emitted >= opts.max_events {
                                            return Err((
                                                format!("status --watch: max events reached"),
                                                1,
                                            ));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        for (proj_id, proj_path) in &known_projects {
            if let Ok(common) = af_git::common_dir(proj_path) {
                let runs_dir = common.join("agent-flow").join("runs");
                if let Ok(entries) = std::fs::read_dir(&runs_dir) {
                    for entry in entries.flatten() {
                        let name = entry.file_name().to_string_lossy().into_owned();
                        if runsel::is_uuidv7(&name)
                            && let Ok(dir) = RunDir::open(&common, &name)
                            && let Ok(bytes) = dir.read_ledger()
                        {
                            let read = af_core::read(&bytes, &name);
                            let key = (proj_id.clone(), name.clone());
                            let last_seq =
                                seen_records.get(&key).copied().unwrap_or(opts.after_seq);
                            let records = read.ledger.records;
                            let tail_seq = records.last().map_or(0, |r| r.seq);
                            if tail_seq > last_seq {
                                if opts.events {
                                    for mut event in events::derive(&name, &records) {
                                        let seq = event["attributes"]["agent_flow.seq"]
                                            .as_u64()
                                            .unwrap_or(0);
                                        if seq <= last_seq {
                                            continue;
                                        }
                                        if let Some(obj) = event.as_object_mut() {
                                            obj.insert("project".to_string(), json!(proj_id));
                                        }
                                        emit(&event)?;
                                        emitted += 1;
                                        if emitted >= opts.max_events {
                                            return Err((
                                                format!("status --watch: max events reached"),
                                                1,
                                            ));
                                        }
                                    }
                                }
                                seen_records.insert(key, tail_seq);
                            }
                        }
                    }
                }
            }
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
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
