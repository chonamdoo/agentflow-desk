//! Read-only, ledger-only cost reporting (design §16.2).
use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::path::{Path, PathBuf};

use rustix::fs::{Mode, OFlags, fstat, openat};

use af_core::ledger::Record;
use af_core::record::{CostStatus, Payload};
use serde_json::{Value, json};

use crate::store::RunDir;
use crate::{Outcome, line};

pub(crate) struct Opts {
    run: Option<String>,
    since: Option<String>,
    by: String,
}

const GROUPS: &[&str] = &[
    "run",
    "attempt",
    "task",
    "node",
    "path",
    "kind",
    "stage",
    "model",
    "composition",
    "strata",
];

fn timestamp(s: &str) -> bool {
    crate::project::epoch_seconds(s)
        .and_then(|n| u64::try_from(n).ok())
        .is_some_and(|n| crate::rfc3339(n) == s)
}

pub(crate) fn parse(args: &[&str]) -> Option<Opts> {
    let (mut run, mut since, mut by) = (None, None, None);
    for pair in args.chunks(2) {
        let [key, val] = pair else { return None };
        match *key {
            "--run" if run.is_none() && crate::is_uuidv7(val) => run = Some((*val).to_owned()),
            "--since" if since.is_none() && timestamp(val) => since = Some((*val).to_owned()),
            "--by" if by.is_none() && GROUPS.contains(val) => by = Some((*val).to_owned()),
            _ => return None,
        }
    }
    if run.is_some() == since.is_some() {
        return None;
    }
    Some(Opts {
        run,
        since,
        by: by.unwrap_or_else(|| "kind".to_owned()),
    })
}

fn snapshot(common: &Path, run: &str) -> Result<Vec<Record>, (String, u8)> {
    for _ in 0..3 {
        let dir =
            RunDir::open(common, run).map_err(|e| (format!("cannot open run {run}: {e}"), 2))?;
        let bytes = dir
            .read_ledger()
            .map_err(|e| (format!("cannot read ledger {run}: {e}"), 2))?;
        let again =
            RunDir::open(common, run).map_err(|e| (format!("cannot reopen run {run}: {e}"), 2))?;
        if !dir
            .same_directory(&again)
            .map_err(|e| (format!("run identity: {e}"), 2))?
        {
            return Err((format!("run {run}: runtime_replaced"), 2));
        }
        if bytes
            != again
                .read_ledger()
                .map_err(|e| (format!("cannot reread ledger {run}: {e}"), 2))?
        {
            continue;
        }
        let read = af_core::read(&bytes, run);
        if let Some(error) = read.error {
            return Err((format!("run {run}: invalid ledger: {error:?}"), 2));
        }
        return Ok(read.ledger.records);
    }
    Err((
        format!("run {run}: ledger changed while reading; retry `af cost`"),
        2,
    ))
}

fn calls(run: &str, records: &[Record]) -> Result<Vec<Value>, (String, u8)> {
    let mut nodes = BTreeMap::new();
    let composition = records.iter().find_map(|r| match &r.payload {
        Payload::BundlePinned(b) => Some(format!("{}@{}", b.graph.id, b.graph.version)),
        _ => None,
    });
    let mut latest: BTreeMap<&str, Value> = BTreeMap::new();
    for r in records {
        match &r.payload {
            Payload::NodeEntered(n) => {
                nodes.insert(
                    n.invocation.as_str(),
                    (n.path.as_str(), Some(n.kind.as_str()), n.task.as_deref()),
                );
            }
            Payload::EdgeTaken(e) => {
                nodes.insert(
                    e.to_invocation.as_str(),
                    (e.to_path.as_str(), None, r.task.as_deref()),
                );
            }
            _ => {}
        }
        let Payload::CostCall(c) = &r.payload else {
            continue;
        };
        let observed = matches!(
            c.status,
            CostStatus::Observed | CostStatus::ObservedFromTranscript
        );
        if c.usd.is_some_and(|usd| !usd.is_finite() || usd < 0.0) {
            return Err((
                format!("run {run}: invalid cost.call amount at seq {}", r.seq),
                2,
            ));
        }
        let previous = latest.get(c.call_id.as_str());
        let invocation = c.node_invocation.as_deref().or_else(|| match previous {
            Some(row) => row["node_invocation"].as_str(),
            None => None,
        });
        let node = invocation.and_then(|inv| nodes.get(inv));
        let task = r.task.as_deref().or_else(|| node.and_then(|n| n.2));
        let attempt = c.attempt.or(r.attempt);
        let mut row = serde_json::to_value(c).map_err(|e| (format!("cost: {e}"), 1))?;
        // A pre-spawn/unobserved record is not a usage observation, even if
        // an older producer left values in its optional fields.
        if !observed {
            for key in [
                "usd",
                "input_tokens",
                "cache_creation_input_tokens",
                "cache_read_input_tokens",
                "output_tokens",
                "total_tokens",
            ] {
                row[key] = Value::Null;
            }
        }
        row["run"] = json!(run);
        row["seq"] = json!(r.seq);
        row["task"] = json!(task);
        row["attempt"] = json!(attempt);
        row["node_invocation"] = json!(invocation);
        row["path"] = json!(node.map(|n| n.0));
        row["stage"] = json!(node.and_then(|n| n.1));
        row["composition"] = json!(composition);
        row["strata"] = Value::Null; // No experiment stratum is recorded in domain ledgers.
        if let Some(previous) = previous {
            for key in [
                "kind",
                "task",
                "attempt",
                "node_invocation",
                "model_requested",
                "kit_version",
                "reserved_usd",
            ] {
                if !previous[key].is_null() && !row[key].is_null() && previous[key] != row[key] {
                    return Err((
                        format!("run {run}: conflicting cost.call {key} at seq {}", r.seq),
                        2,
                    ));
                }
                if row[key].is_null() && !previous[key].is_null() {
                    row[key] = previous[key].clone();
                }
            }
        }
        row["cache_hit_ratio"] = cache_ratio(&row);
        latest.insert(c.call_id.as_str(), row);
    }
    Ok(latest.into_values().collect())
}

fn ratio(numerator: u64, denominator: u64) -> Value {
    if denominator == 0 {
        Value::Null
    } else {
        json!(numerator as f64 / denominator as f64)
    }
}

fn cache_ratio(row: &Value) -> Value {
    let Some(input) = row["input_tokens"].as_u64() else {
        return Value::Null;
    };
    let Some(created) = row["cache_creation_input_tokens"].as_u64() else {
        return Value::Null;
    };
    let Some(read) = row["cache_read_input_tokens"].as_u64() else {
        return Value::Null;
    };
    input
        .checked_add(created)
        .and_then(|v| v.checked_add(read))
        .map_or(Value::Null, |total| ratio(read, total))
}

fn summary(rows: &[Value]) -> Result<Value, (String, u8)> {
    let count = rows.len() as u64;
    let missing = rows.iter().filter(|c| c["usd"].is_null()).count() as u64;
    let known_usd: f64 = rows.iter().filter_map(|r| r["usd"].as_f64()).sum();
    if !known_usd.is_finite() {
        return Err(("cost USD total overflow".to_owned(), 2));
    }
    let mut out = json!({"calls": count, "usd": if missing == 0 { json!(known_usd) } else { Value::Null },
        "known_usd": known_usd, "usd_missing": missing, "usd_null_ratio": ratio(missing, count),
        "node_attribution_ratio": ratio(rows.iter().filter(|r| !r["path"].is_null()).count() as u64, count),
        "task_attribution_ratio": ratio(rows.iter().filter(|r| !r["task"].is_null()).count() as u64, count)});
    for key in [
        "input_tokens",
        "cache_creation_input_tokens",
        "cache_read_input_tokens",
        "output_tokens",
        "total_tokens",
    ] {
        let mut sum = 0u64;
        let mut missing = 0u64;
        for row in rows {
            if let Some(n) = row[key].as_u64() {
                sum = sum
                    .checked_add(n)
                    .ok_or_else(|| (format!("cost {key} total overflow"), 2))?;
            } else {
                missing += 1;
            }
        }
        out[key] = if missing == 0 {
            json!(sum)
        } else {
            Value::Null
        };
        out[format!("{key}_missing")] = json!(missing);
        out[format!("known_{key}")] = json!(sum);
    }
    out["cache_hit_ratio"] = cache_ratio(&out);
    Ok(out)
}

const DIR_FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::DIRECTORY)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::CLOEXEC);

/// Pin the directory identities even when enumeration yields no runs.
struct RunIndex {
    common_path: PathBuf,
    common: OwnedFd,
    root: Option<OwnedFd>,
    runs: Option<OwnedFd>,
}

fn child(parent: &OwnedFd, name: &str) -> std::io::Result<Option<OwnedFd>> {
    match openat(parent, name, DIR_FLAGS, Mode::empty()) {
        Ok(fd) => Ok(Some(fd)),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn same(a: Option<&OwnedFd>, b: Option<&OwnedFd>) -> std::io::Result<bool> {
    match (a, b) {
        (None, None) => Ok(true),
        (Some(a), Some(b)) => {
            let a = fstat(a)?;
            let b = fstat(b)?;
            Ok(a.st_dev == b.st_dev && a.st_ino == b.st_ino)
        }
        _ => Ok(false),
    }
}

impl RunIndex {
    fn open(common_path: &Path) -> std::io::Result<Self> {
        let common = rustix::fs::open(common_path, DIR_FLAGS, Mode::empty())?;
        let root = child(&common, "agent-flow")?;
        let runs = root
            .as_ref()
            .map(|fd| child(fd, "runs"))
            .transpose()?
            .flatten();
        Ok(Self {
            common_path: common_path.to_path_buf(),
            common,
            root,
            runs,
        })
    }

    fn ids(&self) -> std::io::Result<Vec<String>> {
        let mut ids = Vec::new();
        if let Some(runs) = &self.runs {
            for entry in rustix::fs::Dir::read_from(runs)? {
                let entry = entry?;
                if let Ok(name) = entry.file_name().to_str()
                    && crate::is_uuidv7(name)
                {
                    ids.push(name.to_owned());
                }
            }
        }
        af_core::sort::ord(&mut ids);
        Ok(ids)
    }

    fn validate(&self) -> std::io::Result<()> {
        let fresh = Self::open(&self.common_path)?;
        if !same(Some(&self.common), Some(&fresh.common))?
            || !same(self.root.as_ref(), fresh.root.as_ref())?
            || !same(self.runs.as_ref(), fresh.runs.as_ref())?
        {
            return Err(std::io::Error::other(
                "runtime_replaced during run enumeration",
            ));
        }
        Ok(())
    }
}

// Deterministic pathname replacement seam: no file writes or polling.
fn pause(stage: &str) {
    if std::env::var("AF_TEST_COST_PAUSE").ok().as_deref() == Some(stage) {
        let _ =
            rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::STOP);
    }
}

pub(crate) fn run(opts: &Opts) -> Outcome {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let runtime = common.join("agent-flow");
    if let Some(replaced) = af_install::active::replaced_runtime(&runtime) {
        return Err((format!("runtime replaced: {}", replaced.path.display()), 2));
    }
    pause("before_index_open");
    let index = if opts.since.is_some() {
        Some(RunIndex::open(&common).map_err(|e| (format!("cannot open run index: {e}"), 2))?)
    } else {
        None
    };
    let mut ids = match (&opts.run, &index) {
        (Some(run), _) => vec![run.clone()],
        (_, Some(index)) => index
            .ids()
            .map_err(|e| (format!("cannot enumerate runs: {e}"), 2))?,
        _ => unreachable!("parsed cost selector"),
    };
    af_core::sort::ord(&mut ids);
    pause("after_index_read");
    let mut all = Vec::new();
    let mut runs = Vec::new();
    for run in ids {
        let records = snapshot(&common, &run)?;
        // --since selects whole runs by creation time, not call fragments.
        if let Some(since) = &opts.since
            && records.first().is_some_and(|r| r.ts < *since)
        {
            continue;
        }
        runs.push(run.clone());
        all.extend(calls(&run, &records)?);
    }
    let key = match opts.by.as_str() {
        "node" => "node_invocation",
        "model" => "model_observed",
        key => key,
    };
    let mut grouped: BTreeMap<String, (Value, Vec<Value>)> = BTreeMap::new();
    for row in &all {
        // Attempts, tasks and invocations are run-local identities.
        let value =
            if ["attempt", "task", "node"].contains(&opts.by.as_str()) && !row[key].is_null() {
                json!({"run": row["run"], key: row[key]})
            } else {
                row[key].clone()
            };
        grouped
            .entry(value.to_string())
            .or_insert_with(|| (value, Vec::new()))
            .1
            .push(row.clone());
    }
    let groups = grouped
        .into_values()
        .map(|(key, rows)| {
            let mut out = summary(&rows)?;
            out["key"] = key;
            Ok(out)
        })
        .collect::<Result<Vec<_>, (String, u8)>>()?;
    if let Some(index) = index {
        index
            .validate()
            .map_err(|e| (format!("run index changed: {e}; retry `af cost`"), 2))?;
    }
    Ok((
        line(
            &json!({"format": "af-cost/1", "run": opts.run, "since": opts.since,
        "by": opts.by, "runs": runs, "summary": summary(&all)?, "calls": all, "groups": groups,
        "coverage": "controller_spawned_only_plus_observed_host_transcripts", "currency": "USD",
        "valuation": "recorded_estimate_not_billing"}),
        ),
        0,
    ))
}
