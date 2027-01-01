//! Property check over real ledgers (harness spec S1, S2, S3, S8-real, S10, S11, S12).
//!
//! `cargo run -p af-cli --example harness_seeds -- [--run-id ID] <ledger-file | dir>...`
//!
//! A directory is searched recursively for `ledger.jsonl` (the run id is the
//! ledger's parent directory name). An explicit file argument is checked
//! whatever its name. Its run id is, for a file called `ledger.jsonl`, the parent
//! directory name, canonicalized so `./ledger.jsonl` binds to the real directory
//! (`--run-id` never overrides a directory binding; a directory without a name is
//! a walk error, rc 2); for any
//! other name, `--run-id` if given, else the `run` of its first record (the hash
//! chain still binds every other record to it). `--run-id` is global (the last
//! one wins) and applies only to explicit files not named `ledger.jsonl`.
//! A directory argument that yields no ledger fails the run (`{"no_ledgers_arg": idx}`).
//! Every ledger line (readable or not) prints `run` only if it is UUID-shaped
//! (whatever its source); otherwise `"run": null`.
//! An entry named `ledger.jsonl` met by the walk is followed if it is a symlink to a
//! regular file; a dangling/non-regular one (directory, fifo, ...) is a walk error.
//! Attribution: the product itself attributes records differently in different places
//! (task-scoped reservation lookups use envelope task + payload attempt, `published()`
//! uses envelope task + payload attempt, `running_generation`/`stopped_quiescent` use
//! envelope task + payload attempt, `instance_work` matches `attempt.cancelled` by payload
//! task + payload attempt with no envelope check and otherwise uses envelope task +
//! envelope attempt, `provider_closed` uses envelope task + envelope attempt). This tool's attribution is equivalent to all of them on
//! consistent input (envelope == payload). Any record where envelope and payload
//! disagree, or the envelope lacks a value the payload has, is counted as
//! `inconsistent` and makes the status `inconsistent` (rc 2, not judged). Some ledgers
//! the core reader accepts are therefore deliberately rejected here as inconsistent;
//! that is an intended classification, not a reader bug.
//!
//! `HARNESS_DEBUG` (env) makes the tool print extra debug lines (record kinds, seq,
//! decision names). It is debug-only: do not use it, or share its output, for results
//! on private ledgers.
//! Output is one JSON line per ledger (an index and the run id, never the
//! path) plus a totals line with a `status`, and never contains ledger content:
//! only seq, record kind, property id and Decision/Blocked reason names.
//! Exit 0 only for status `ok`; 1 on violations; 2 when no ledger was checked,
//! a ledger was unreadable, a path could not be walked, or a ledger is inconsistent.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use af_core::decision::Decision;
use af_core::ledger::{Record, read, sha256_hex};
use af_core::next::{column, fold, next};
use af_core::record::Payload;
use af_core::recovery::{Class, of_decision, reason};
use serde_json::{Value, json};

const FULL: usize = 1500;

struct Violation {
    property: &'static str,
    seq: u64,
    kind: String,
}

fn name(d: &Decision) -> String {
    match d {
        Decision::Blocked(b) => format!("blocked({})", reason(b)),
        other => serde_json::to_value(other)
            .ok()
            .and_then(|v| v.get("decision").and_then(Value::as_str).map(String::from))
            .unwrap_or_else(|| "?".into()),
    }
}

/// A ledger to check; `explicit` files are those named on the command line.
struct Target {
    path: PathBuf,
    explicit: bool,
}

/// Walk errors are counted, never printed with their path (`arg` is the argument index).
/// An entry named `ledger.jsonl` found by the walk is followed (a symlink to a regular
/// file is checked); one that cannot be processed as a regular file (dangling symlink,
/// directory, fifo, ...) is a walk error, never silently skipped.
fn walk(path: &Path, explicit: bool, out: &mut Vec<Target>, errors: &mut u64) {
    let is_ledger_name = path.file_name().is_some_and(|n| n == "ledger.jsonl");
    if !explicit && is_ledger_name {
        match std::fs::metadata(path) {
            Ok(m) if m.is_file() => out.push(Target {
                path: path.to_path_buf(),
                explicit,
            }),
            _ => *errors += 1,
        }
        return;
    }
    let meta = if explicit {
        std::fs::metadata(path)
    } else {
        std::fs::symlink_metadata(path)
    };
    let Ok(meta) = meta else {
        *errors += 1;
        return;
    };
    if meta.is_dir() {
        let Ok(rd) = std::fs::read_dir(path) else {
            *errors += 1;
            return;
        };
        let mut entries: Vec<PathBuf> = Vec::new();
        for e in rd {
            match e {
                Ok(e) => entries.push(e.path()),
                Err(_) => *errors += 1,
            }
        }
        entries.sort();
        for e in entries {
            walk(&e, false, out, errors);
        }
    } else if meta.is_file() && explicit {
        out.push(Target {
            path: path.to_path_buf(),
            explicit,
        });
    } else if explicit {
        *errors += 1;
    }
}

fn prefixes(n: usize) -> Vec<usize> {
    if n <= FULL {
        (1..=n).collect()
    } else {
        let mut v: BTreeSet<usize> = (1..=n).filter(|k| k % 10 == 0).collect();
        v.extend(n.saturating_sub(49)..=n);
        v.into_iter().collect()
    }
}

/// The `(task, attempt)` a record is about. The product is not uniform here (see the
/// module doc: some lookups use envelope task + payload attempt, others envelope task +
/// envelope attempt, and `instance_work` matches `attempt.cancelled` by payload task +
/// payload attempt with no envelope check); this function takes the payload's own task/attempt where the
/// payload carries them (`attempt.reserved`, `attempt.cancelled`: task and attempt;
/// `managed.allocated`, `managed.stopped`, `task.published`: attempt, under the envelope
/// task), else the envelope's. That equals every product variant when envelope and
/// payload agree; when they do not, the record is flagged inconsistent (second value)
/// and not judged, even if the core reader accepts such a ledger (intended).
/// The second value is whether the envelope disagrees with the payload: a different
/// task or attempt, or a missing envelope task/attempt where the payload has one.
fn attribute(r: &Record) -> (Option<(String, u64)>, bool) {
    let (ptask, pattempt): (Option<&str>, Option<u64>) = match &r.payload {
        Payload::AttemptReserved(a) => (Some(a.task.as_str()), Some(a.attempt)),
        Payload::AttemptCancelled(c) => (Some(c.task.as_str()), Some(c.attempt)),
        Payload::ManagedAllocated(a) => (None, Some(a.attempt)),
        Payload::ManagedStopped(s) => (None, Some(s.attempt)),
        Payload::TaskPublished(p) => (None, Some(p.attempt)),
        _ => (None, None),
    };
    let mut bad = false;
    if let Some(t) = ptask {
        bad |= r.task.as_deref() != Some(t);
    }
    if let Some(a) = pattempt {
        bad |= r.attempt != Some(a);
        bad |= r.task.is_none();
    }
    let task = ptask.map(String::from).or_else(|| r.task.clone());
    let attempt = pattempt.or(r.attempt);
    (task.zip(attempt), bad)
}

/// S2 (INV-4: at most one running generation per task) and S3 (a cancelled
/// attempt never has task.published / task.evidenced / integration.merged,
/// before or after the cancel record). Attribution follows [`attribute`]. Returns
/// the number of records whose envelope disagrees with their payload.
fn s2_s3(records: &[Record], v: &mut Vec<Violation>) -> usize {
    let mut inconsistent = 0;
    let cancelled: BTreeSet<(String, u64)> = records
        .iter()
        .filter(|r| matches!(r.payload, Payload::AttemptCancelled(_)))
        .filter_map(|r| attribute(r).0)
        .collect();
    let mut open: BTreeSet<(String, u64)> = BTreeSet::new();
    for r in records {
        let (key, bad) = attribute(r);
        inconsistent += usize::from(bad);
        match &r.payload {
            Payload::ManagedAllocated(_) | Payload::AttemptReserved(_) => {
                let allocated = matches!(r.payload, Payload::ManagedAllocated(_));
                if let Some((t, a)) = &key {
                    if open.iter().any(|(ot, oa)| ot == t && oa != a) {
                        v.push(Violation {
                            property: "S2",
                            seq: r.seq,
                            kind: r.kind.clone(),
                        });
                    }
                    if allocated {
                        open.insert((t.clone(), *a));
                    }
                }
            }
            // Only the quiescent stop receipt is proof of stop (design 7.1a;
            // `State::running_generation`): a non-quiescent stop closes nothing.
            Payload::ManagedStopped(s) if s.quiescent => {
                if let Some(kk) = &key {
                    open.remove(kk);
                }
            }
            Payload::TaskPublished(_)
            | Payload::TaskEvidenced(_)
            | Payload::IntegrationMerged(_) => {
                if let Some(kk) = &key
                    && cancelled.contains(kk)
                {
                    v.push(Violation {
                        property: "S3",
                        seq: r.seq,
                        kind: r.kind.clone(),
                    });
                }
            }
            _ => {}
        }
    }
    inconsistent
}

struct Outcome {
    records: usize,
    inconsistent: usize,
    prefixes: usize,
    sampled: bool,
    abort_only: usize,
    unproven: usize,
    pre_bundle: usize,
    done_after_unproven: bool,
    done_after_pre_bundle: bool,
    worker_errors: usize,
    released: usize,
}

fn check(bytes: &[u8], run: &str, v: &mut Vec<Violation>) -> Option<Outcome> {
    let rd = read(bytes, run);
    if rd.error.is_some() {
        return None;
    }
    let records: &[Record] = &rd.ledger.records;
    let n = records.len();
    let col = column(records);
    let col2 = column(records);
    let hash = |c: &[Decision]| sha256_hex(&serde_json::to_vec(c).unwrap_or_default());
    if col != col2 || hash(&col) != hash(&col2) {
        v.push(Violation {
            property: "S1",
            seq: 0,
            kind: "column_nondeterministic".into(),
        });
    }
    let mut abort_only = 0;
    let mut abort_pending: Option<String> = None;
    let (mut unproven, mut pre_bundle) = (0usize, 0usize);
    let (mut pend_unproven, mut pend_pre) = (false, false);
    let (mut done_unproven, mut done_pre) = (false, false);
    let mut bundle_seen = false;
    let mut worker_errors = 0usize;
    let mut released = 0usize;
    let mut abort_seq = 0u64;
    let mut first_seen: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
    let mut perr: BTreeSet<(String, u64)> = BTreeSet::new();
    let mut published: BTreeSet<(String, u64)> = BTreeSet::new();
    let sample: BTreeSet<usize> = prefixes(n).into_iter().collect();
    let inconsistent = s2_s3(records, v);
    for (i, r) in records.iter().enumerate() {
        let k = i + 1;
        bundle_seen |= r.kind == "bundle.pinned";
        let key = attribute(r).0;
        // S10
        match &r.payload {
            Payload::ProviderError(e)
                if e.provider_reported() && e.kind == af_core::taxonomy::ProviderKind::Worker =>
            {
                worker_errors += 1;
                if let Some(kk) = key.clone() {
                    if published.contains(&kk) {
                        v.push(Violation {
                            property: "S10",
                            seq: r.seq,
                            kind: r.kind.clone(),
                        });
                    }
                    perr.insert(kk);
                }
            }
            Payload::TaskPublished(_) => {
                if let Some(kk) = key.clone() {
                    if perr.contains(&kk) {
                        v.push(Violation {
                            property: "S10",
                            seq: r.seq,
                            kind: r.kind.clone(),
                        });
                    }
                    published.insert(kk);
                }
            }
            _ => {}
        }
        // S8-real
        match &r.payload {
            Payload::RunAborted(_) => {
                abort_pending = None;
                pend_unproven = false;
                pend_pre = false;
            }
            Payload::SpecObserved(o) => {
                if let Some(d) = &o.delta_digest {
                    first_seen.entry(d.clone()).or_insert(r.seq);
                }
            }
            Payload::SpecDeltaConfirmed(c) => {
                // Only a delta first observed after the judged prefix is new
                // input; confirming an already-observed one is recovery (A).
                if first_seen
                    .get(&c.delta_digest)
                    .is_some_and(|first| *first > abort_seq)
                    && abort_pending.take().is_some()
                {
                    released += 1;
                }
            }
            Payload::RunDone(_) if abort_pending.is_none() && (pend_unproven || pend_pre) => {
                done_unproven |= pend_unproven;
                done_pre |= pend_pre;
            }
            Payload::RunDone(_) if abort_pending.is_some() => {
                done_unproven |= pend_unproven;
                done_pre |= pend_pre;
                v.push(Violation {
                    property: "S8",
                    seq: r.seq,
                    kind: format!(
                        "abort_only_then_done:{}",
                        abort_pending.take().unwrap_or_default()
                    ),
                });
            }
            _ => {}
        }
        if let Decision::Blocked(_) = &col[i]
            && let Some((Class::AbortOnly, _)) = of_decision(&records[..k], &col[i])
        {
            abort_only += 1;
            if std::env::var_os("HARNESS_DEBUG").is_some() {
                eprintln!(
                    "abort_only seq={} kind={} decision={}",
                    r.seq,
                    r.kind,
                    name(&col[i])
                );
            }
            if !bundle_seen {
                pre_bundle += 1;
                pend_pre = true;
            } else if af_core::recovery::managed_unknown_unproven(&records[..k]) {
                unproven += 1;
                pend_unproven = true;
            } else {
                abort_pending = Some(name(&col[i]));
                abort_seq = r.seq;
            }
        }
        // S1/S12 at sampled prefixes
        if sample.contains(&k) {
            let st = fold(&records[..k]);
            let d = st.decide();
            if d != col[i] {
                v.push(Violation {
                    property: "S1",
                    seq: r.seq,
                    kind: format!("fold_vs_column:{}", name(&d)),
                });
            }
            if let Decision::Blocked(_) = &col[i] {
                let a = of_decision(&records[..k], &col[i]);
                let b = of_decision(&records[..k], &col[i]);
                if a != b {
                    v.push(Violation {
                        property: "S1",
                        seq: r.seq,
                        kind: "of_decision_nondeterministic".into(),
                    });
                }
            }
            if !st.provider_closed().is_empty()
                && (!st.spawnable().is_empty() || matches!(d, Decision::Spawn | Decision::Done))
            {
                v.push(Violation {
                    property: "S12",
                    seq: r.seq,
                    kind: name(&d),
                });
            }
        }
    }
    // S11
    if bytes.len() < 2 {
        return Some(Outcome {
            records: n,
            inconsistent,
            prefixes: sample.len(),
            sampled: n > FULL,
            abort_only,
            unproven,
            pre_bundle,
            done_after_unproven: done_unproven,
            done_after_pre_bundle: done_pre,
            worker_errors,
            released,
        });
    }
    let last_start = bytes[..bytes.len() - 1]
        .iter()
        .rposition(|b| *b == b'\n')
        .map_or(0, |p| p + 1);
    let last_len = bytes.len() - 1 - last_start;
    let variants: [(&str, Vec<u8>); 3] = [
        ("drop_final_lf", bytes[..bytes.len() - 1].to_vec()),
        (
            "half_last_line",
            bytes[..last_start + last_len / 2].to_vec(),
        ),
        ("one_byte_last_line", bytes[..last_start + 1].to_vec()),
    ];
    for (label, b) in variants {
        let d = next(&b, run);
        if d != Decision::Blocked(af_core::decision::Blocked::LedgerCorrupt) {
            v.push(Violation {
                property: "S11",
                seq: records.last().map_or(0, |r| r.seq),
                kind: format!("{label}:{}", name(&d)),
            });
        }
    }
    Some(Outcome {
        records: n,
        inconsistent,
        prefixes: sample.len(),
        sampled: n > FULL,
        abort_only,
        unproven,
        pre_bundle,
        done_after_unproven: done_unproven,
        done_after_pre_bundle: done_pre,
        worker_errors,
        released,
    })
}

fn is_uuid(s: &str) -> bool {
    s.len() == 36
        && s.char_indices().all(|(i, c)| match i {
            8 | 13 | 18 | 23 => c == '-',
            _ => c.is_ascii_hexdigit(),
        })
}

/// The run id of a ledger (from a directory name, `--run-id` or the first record);
/// the caller prints it only if it is UUID-shaped, whatever its source.
/// `None`: a `ledger.jsonl` whose directory has no name (a walk error).
fn run_of(t: &Target, bytes: &[u8], forced: Option<&str>) -> Option<String> {
    let named = t.path.file_name().is_some_and(|n| n == "ledger.jsonl");
    if named || !t.explicit {
        // Canonicalized so `./ledger.jsonl` binds to its real directory name.
        let dir = match t.path.parent() {
            Some(d) if !d.as_os_str().is_empty() => d,
            _ => Path::new("."),
        };
        let name = std::fs::canonicalize(dir)
            .ok()
            .and_then(|d| d.file_name().and_then(|s| s.to_str()).map(String::from))?;
        return Some(name);
    }
    if let Some(r) = forced {
        return Some(r.to_string());
    }
    let first = bytes.split(|b| *b == b'\n').next().unwrap_or(&[]);
    let run = serde_json::from_slice::<Value>(first)
        .ok()
        .and_then(|v| v.get("run").and_then(Value::as_str).map(String::from))
        .unwrap_or_default();
    Some(run)
}

fn main() {
    let mut files = Vec::new();
    let mut walk_errors = 0u64;
    let mut empty_args = 0u64;
    let mut forced: Option<String> = None;
    let mut args = std::env::args().skip(1).enumerate();
    while let Some((idx, a)) = args.next() {
        if a == "--run-id" {
            let Some((_, id)) = args.next() else {
                eprintln!("--run-id needs a value");
                std::process::exit(2);
            };
            forced = Some(id);
            continue;
        }
        let before = walk_errors;
        let (n_before, is_dir) = (files.len(), Path::new(&a).is_dir());
        walk(Path::new(&a), true, &mut files, &mut walk_errors);
        if is_dir && files.len() == n_before && walk_errors == before {
            empty_args += 1;
            println!("{}", json!({"no_ledgers_arg": idx}));
        }
        if walk_errors > before {
            println!(
                "{}",
                json!({"walk_errors": walk_errors - before, "arg": idx})
            );
        }
    }
    let (mut ledgers, mut recs, mut pre, mut unread, mut viol) = (0u64, 0u64, 0u64, 0u64, 0u64);
    let mut incons = 0u64;
    let mut sampled_ledgers = 0u64;
    let mut abort_total = 0u64;
    let (mut released_total, mut werr_total) = (0u64, 0u64);
    let (mut unproven_total, mut pre_total) = (0u64, 0u64);
    let (mut done_unproven_ledgers, mut done_pre_ledgers) = (0u64, 0u64);
    for (index, f) in files.iter().enumerate() {
        let Ok(bytes) = std::fs::read(&f.path) else {
            unread += 1;
            println!("{}", json!({"index": index, "unreadable": true}));
            continue;
        };
        let Some(run) = run_of(f, &bytes, forced.as_deref()) else {
            walk_errors += 1;
            println!("{}", json!({"walk_errors": 1, "index": index}));
            continue;
        };
        let shown = is_uuid(&run).then_some(run.as_str());
        let mut v = Vec::new();
        match check(&bytes, &run, &mut v) {
            None => {
                unread += 1;
                println!(
                    "{}",
                    json!({"index": index, "run": shown, "unreadable": true})
                );
            }
            Some(o) => {
                ledgers += 1;
                recs += o.records as u64;
                incons += o.inconsistent as u64;
                pre += o.prefixes as u64;
                sampled_ledgers += u64::from(o.sampled);
                abort_total += o.abort_only as u64;
                unproven_total += o.unproven as u64;
                pre_total += o.pre_bundle as u64;
                released_total += o.released as u64;
                werr_total += o.worker_errors as u64;
                done_unproven_ledgers += u64::from(o.done_after_unproven);
                done_pre_ledgers += u64::from(o.done_after_pre_bundle);
                viol += v.len() as u64;
                let vs: Vec<Value> = v
                    .iter()
                    .map(|x| json!({"property": x.property, "seq": x.seq, "kind": x.kind}))
                    .collect();
                println!(
                    "{}",
                    json!({"index": index, "run": shown, "records": o.records, "inconsistent": o.inconsistent,
                           "prefixes": o.prefixes,
                           "prefixes_sampled": o.sampled,
                           "abort_only_prefixes": o.abort_only,
                           "abort_only_unproven_stop": o.unproven,
                           "abort_only_pre_bundle": o.pre_bundle,
                           "abort_only_released_by_revision": o.released,
                           "provider_reported_worker_errors": o.worker_errors, "violations": vs})
                );
            }
        }
    }
    let (status, code) = if walk_errors > 0 {
        ("walk_errors", 2)
    } else if unread > 0 {
        ("unreadable", 2)
    } else if incons > 0 {
        ("inconsistent", 2)
    } else if ledgers == 0 || empty_args > 0 {
        ("no_ledgers", 2)
    } else if viol > 0 {
        ("violations", 1)
    } else {
        ("ok", 0)
    };
    println!(
        "{}",
        json!({"totals": {"status": status, "ledgers": ledgers, "unreadable": unread,
               "walk_errors": walk_errors, "no_ledgers_args": empty_args, "ledgers_prefixes_sampled": sampled_ledgers,
               "records": recs, "inconsistent": incons,
               "prefixes": pre, "abort_only_prefixes": abort_total,
               "abort_only_unproven_stop": unproven_total,
               "abort_only_pre_bundle": pre_total,
               "abort_only_released_by_revision": released_total,
               "provider_reported_worker_errors": werr_total,
               "ledgers_done_after_unproven_stop": done_unproven_ledgers,
               "ledgers_done_after_pre_bundle": done_pre_ledgers, "violations": viol}})
    );
    std::process::exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::record::{Actor, ActorKind, parse_payload};

    fn rec(seq: u64, kind: &str, task: &str, attempt: u64, payload: Value) -> Record {
        rec_env(seq, kind, Some(task), Some(attempt), payload)
    }

    fn rec_env(
        seq: u64,
        kind: &str,
        task: Option<&str>,
        attempt: Option<u64>,
        payload: Value,
    ) -> Record {
        Record {
            seq,
            ts: "2026-01-01T00:00:00Z".into(),
            kind: kind.into(),
            task: task.map(String::from),
            attempt,
            actor: Actor {
                kind: ActorKind::Ci,
                host: None,
                host_version: None,
                session_id: None,
                agent_id: None,
                user: None,
            },
            payload: parse_payload(kind, payload).expect("payload"),
            hash: String::new(),
        }
    }

    fn reserved(seq: u64, task: &str, attempt: u64) -> Record {
        rec(
            seq,
            "attempt.reserved",
            task,
            attempt,
            json!({"task": task, "attempt": attempt, "nonce": "n", "cause": "initial"}),
        )
    }

    fn allocated(seq: u64, task: &str, attempt: u64) -> Record {
        rec(
            seq,
            "managed.allocated",
            task,
            attempt,
            json!({"generation": 1, "invocation": "i", "attempt": attempt, "path": "p",
                   "base_oid": "b", "task_ref": "r", "expected_integration": "e",
                   "manifest_digest": "d"}),
        )
    }

    fn stopped(seq: u64, task: &str, attempt: u64, quiescent: bool) -> Record {
        rec(
            seq,
            "managed.stopped",
            task,
            attempt,
            json!({"generation": 1, "invocation": "i", "attempt": attempt, "quiescent": quiescent,
                   "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
        )
    }

    fn cancelled(seq: u64, task: &str, attempt: u64) -> Record {
        rec(
            seq,
            "attempt.cancelled",
            task,
            attempt,
            json!({"task": task, "attempt": attempt,
                   "authorized_by": {"kind": "human", "channel": "chat"}}),
        )
    }

    fn published(seq: u64, task: &str, attempt: u64) -> Record {
        rec(
            seq,
            "task.published",
            task,
            attempt,
            json!({"generation": 1, "invocation": "i", "attempt": attempt, "candidate": "c",
                   "tree_hash": "t", "base_oid": "b", "task_ref": "r", "changed_paths": [],
                   "changed_paths_digest": "d", "changed_paths_truncated": false}),
        )
    }

    fn props(records: &[Record]) -> Vec<(&'static str, u64)> {
        let mut v = Vec::new();
        assert_eq!(s2_s3(records, &mut v), 0, "unexpected inconsistency");
        v.iter().map(|x| (x.property, x.seq)).collect()
    }

    #[test]
    fn a_clean_ledger_has_no_violation() {
        let l = [
            reserved(1, "t1", 1),
            allocated(2, "t1", 1),
            stopped(3, "t1", 1, true),
            reserved(4, "t1", 2),
            allocated(5, "t1", 2),
            published(6, "t1", 2),
        ];
        assert!(props(&l).is_empty());
    }

    #[test]
    fn a_non_quiescent_stop_does_not_close_the_generation() {
        let l = [
            reserved(1, "t1", 1),
            allocated(2, "t1", 1),
            stopped(3, "t1", 1, false),
            reserved(4, "t1", 2),
            allocated(5, "t1", 2),
        ];
        assert_eq!(props(&l), vec![("S2", 4), ("S2", 5)]);
    }

    #[test]
    fn a_publish_of_a_cancelled_attempt_is_a_violation_in_either_order() {
        let after = [cancelled(1, "t1", 1), published(2, "t1", 1)];
        let before = [published(1, "t1", 1), cancelled(2, "t1", 1)];
        assert_eq!(props(&after), vec![("S3", 2)]);
        assert_eq!(props(&before), vec![("S3", 1)]);
        // another attempt of the same task is not affected
        assert!(props(&[cancelled(1, "t1", 1), published(2, "t1", 2)]).is_empty());
    }

    fn incons(records: &[Record]) -> (Vec<(&'static str, u64)>, usize) {
        let mut v = Vec::new();
        let n = s2_s3(records, &mut v);
        (v.iter().map(|x| (x.property, x.seq)).collect(), n)
    }

    #[test]
    fn payload_attempt_is_used_when_the_envelope_attempt_is_missing() {
        // (i) attempt 1 allocated without an envelope attempt; attempt 2 overlaps it.
        let mut a1 = allocated(2, "t1", 1);
        a1.attempt = None;
        let l = [
            reserved(1, "t1", 1),
            a1,
            reserved(3, "t1", 2),
            allocated(4, "t1", 2),
        ];
        let (p, n) = incons(&l);
        assert_eq!(p, vec![("S2", 3), ("S2", 4)]);
        assert_eq!(n, 1);
    }

    #[test]
    fn a_stop_closes_the_payload_attempt_not_the_envelope_one() {
        // (ii) envelope attempt 1, payload attempt 99: attempt 1 stays open.
        let mut s = stopped(3, "t1", 99, true);
        s.attempt = Some(1);
        let l = [
            reserved(1, "t1", 1),
            allocated(2, "t1", 1),
            s,
            reserved(4, "t1", 2),
        ];
        let (p, n) = incons(&l);
        assert_eq!(p, vec![("S2", 4)]);
        assert_eq!(n, 1);
    }

    #[test]
    fn a_cancel_binds_the_payload_task_and_attempt() {
        // (iii) envelope says t9/7, payload says t1/1: a publish of t1/1 is still caught.
        let mut c = cancelled(1, "t1", 1);
        c.task = Some("t9".into());
        c.attempt = Some(7);
        let (p, n) = incons(&[c, published(2, "t1", 1)]);
        assert_eq!(p, vec![("S3", 2)]);
        assert_eq!(n, 1);
    }

    #[test]
    fn a_missing_envelope_task_is_inconsistent() {
        let r = rec_env(
            1,
            "managed.allocated",
            None,
            Some(1),
            json!({"generation": 1, "invocation": "i", "attempt": 1, "path": "p",
                   "base_oid": "b", "task_ref": "r", "expected_integration": "e",
                   "manifest_digest": "d"}),
        );
        assert_eq!(incons(&[r]).1, 1);
    }

    /// A scratch directory removed on drop, even when the test fails.
    struct Scratch(PathBuf);

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn scratch(tag: &str) -> Scratch {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let d = std::env::temp_dir().join(format!(
            "harness-seeds-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        std::fs::create_dir_all(&d).expect("scratch");
        Scratch(d)
    }

    fn walked(root: &Path) -> (usize, u64) {
        let (mut out, mut errors) = (Vec::new(), 0);
        walk(root, true, &mut out, &mut errors);
        (out.len(), errors)
    }

    #[test]
    fn the_walk_never_skips_an_unprocessable_ledger_entry() {
        let guard = scratch("walk");
        let root = guard.0.clone();
        std::fs::create_dir_all(root.join("a")).unwrap();
        std::fs::write(root.join("a/ledger.jsonl"), b"").unwrap();
        assert_eq!(walked(&root), (1, 0));
        // dangling symlink named ledger.jsonl
        std::fs::create_dir_all(root.join("b")).unwrap();
        std::os::unix::fs::symlink(root.join("missing"), root.join("b/ledger.jsonl")).unwrap();
        assert_eq!(walked(&root), (1, 1));
        // a directory named ledger.jsonl
        std::fs::create_dir_all(root.join("c/ledger.jsonl")).unwrap();
        assert_eq!(walked(&root), (1, 2));
        // a symlink to a regular file is followed and checked
        std::fs::create_dir_all(root.join("d")).unwrap();
        std::os::unix::fs::symlink(root.join("a/ledger.jsonl"), root.join("d/ledger.jsonl"))
            .unwrap();
        assert_eq!(walked(&root), (2, 2));
    }
}
