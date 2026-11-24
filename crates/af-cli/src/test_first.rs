//! The controller RED/GREEN probe of a `test_first` node (proposal
//! `docs/design/proposals/bugfix-evidence-graph.md` §3.2, design §9
//! `evidence.test_first`).
//!
//! `continue` calls [`probe`] when the active invocation is a `test_first`
//! node without a bound `evidence.test_first`. Every judgement input is a
//! controller observation: verify receipts of the task's base, of the RED
//! candidates and of HEAD (the same pinned gates, sandbox and provisioning
//! as the verify job, `verify::probe`), the first-parent chain and diffs
//! from the base, and the `test_closure` blobs. The plan's `test_first`
//! names the tests (`kind`, `test_ids`); it never decides whether they held.
//!
//! Exactly one `evidence.test_first` is appended per probe. The interpreter
//! routes `green` only when `green.sha` is HEAD (and, for `new`, `red` is
//! recorded); an unmet binding records `green.sha: ""` (no sha was found
//! green under the binding) and routes `missing`.

use af_core::ledger::{Record, canonical, sha256_hex};
use af_core::record::{Payload, VerifyResult};
use af_evidence::glob;
use af_evidence::test_first::{self as tf, Kind, Missing};
use serde_json::{Map, Value, json};

use crate::verify::{self, Context};

type Fail = (String, u8);

/// `policy.max_red_probes` (design §9): no policy key pins it yet, so the
/// design's default is the kit constant.
const MAX_RED_PROBES: usize = 2;

/// What [`probe`] did.
pub struct Probed {
    /// The seqs this call appended.
    pub appended: Vec<u64>,
    /// `green`, `missing:<why>`, or why nothing was recorded.
    pub outcome: String,
    /// Whether an `evidence.test_first` was appended.
    pub recorded: bool,
    pub timed_out: bool,
}

pub(crate) enum Verified {
    Ready(tf::Run, Option<u64>),
    BundleInvalid,
    TimedOut,
}

/// The plan task's `test_first` (the latest validated plan rev, read from
/// the run's pinned copy and checked against `plan.proposed.plan_digest`).
fn plan_task(cx: &Context<'_>, records: &[Record]) -> Option<(String, Kind, Vec<String>)> {
    let at = records
        .iter()
        .rposition(|r| matches!(r.payload, Payload::PlanValidated(_)))?;
    let Payload::PlanValidated(validated) = &records[at].payload else {
        return None;
    };
    let digest = records[..at].iter().rev().find_map(|r| match &r.payload {
        Payload::PlanProposed(p) => Some(p.plan_digest.clone()),
        _ => None,
    })?;
    let bytes = cx
        .dir
        .read_in("plan", &format!("{}.json", validated.rev))
        .ok()??;
    if sha256_hex(&bytes) != digest {
        return None;
    }
    let value: Value = serde_json::from_slice(&bytes).ok()?;
    value["tasks"].as_array()?.iter().find_map(|task| {
        let tf = task.get("test_first")?;
        let kind = match tf["kind"].as_str()? {
            "new" => Kind::New,
            "repair" => Kind::Repair,
            _ => return None,
        };
        let ids: Vec<String> = tf["test_ids"]
            .as_array()?
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        Some((task["task_id"].as_str()?.to_owned(), kind, ids))
    })
}

pub(crate) fn git(cx: &Context<'_>, args: &[&str]) -> Result<Vec<u8>, Fail> {
    cx.ctl
        .observe(cx.leader, args)
        .map_err(|e| (format!("test_first probe: git {}: {e}", args[0]), 1))
}

fn tree_of(cx: &Context<'_>, sha: &str) -> Result<String, Fail> {
    let out = git(cx, &["rev-parse", "--verify", &format!("{sha}^{{tree}}")])?;
    Ok(String::from_utf8_lossy(&out).trim().to_owned())
}

/// The paths of `git diff base sha` (no renames), minus the run's spec
/// artifact (a controller-pinned file the worker commits, §9 R11 D-R14:
/// neither a test nor a fix).
pub(crate) fn changed(
    cx: &Context<'_>,
    base: &str,
    sha: &str,
    spec: &[String],
) -> Result<Vec<String>, Fail> {
    let out = git(
        cx,
        &[
            "diff",
            "--name-only",
            "-z",
            "--no-renames",
            "--no-ext-diff",
            base,
            sha,
        ],
    )?;
    Ok(out
        .split(|b| *b == 0)
        .filter(|f| !f.is_empty())
        .map(|f| String::from_utf8_lossy(f).into_owned())
        .filter(|p| !spec.contains(p))
        .collect())
}

/// `(path, blob)` of every closure file at `sha` (`git ls-tree`).
pub(crate) fn closure_blobs(
    cx: &Context<'_>,
    sha: &str,
    closure: &[String],
) -> Result<Vec<(String, String)>, Fail> {
    let out = git(cx, &["ls-tree", "-r", "-z", "--full-tree", sha])?;
    let mut blobs = Vec::new();
    for entry in out.split(|b| *b == 0).filter(|f| !f.is_empty()) {
        let entry = String::from_utf8_lossy(entry);
        let Some((meta, path)) = entry.split_once('\t') else {
            continue;
        };
        let mut words = meta.split(' ');
        let (_, kind, oid) = (words.next(), words.next(), words.next());
        if kind == Some("blob") && glob::any(closure, path) {
            blobs.push((path.to_owned(), oid.unwrap_or("").to_owned()));
        }
    }
    af_core::sort::ord(&mut blobs);
    Ok(blobs)
}

/// The probe's view of `(sha, tree)`: every stack's latest completed
/// receipt. A stack without one, or with anything but a non-flaky
/// `green|fail`, is no normal exit (an environment outcome is never RED).
fn run_of(
    cx: &Context<'_>,
    records: &[Record],
    sha: &str,
    tree: &str,
    stacks: &[String],
) -> (tf::Run, Option<u64>) {
    let mut normal = true;
    let mut failed = false;
    let mut cases = Vec::new();
    let mut last = None;
    for stack in stacks {
        let found = records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceVerify(v)
                if v.sha == sha
                    && v.tree_hash == tree
                    && v.stack_id.as_deref() == Some(stack.as_str())
                    && v.result != VerifyResult::Incomplete =>
            {
                Some((r.seq, v))
            }
            _ => None,
        });
        match found {
            Some((seq, v))
                if !v.flaky && matches!(v.result, VerifyResult::Green | VerifyResult::Fail) =>
            {
                failed |= v.result == VerifyResult::Fail;
                cases.extend(verify::receipt_cases(cx.dir, seq));
                last = last.max(Some(seq));
            }
            _ => normal = false,
        }
    }
    let run = tf::Run {
        normal_exit: normal && !stacks.is_empty(),
        exit_code: Some(i32::from(failed)),
        cases,
    };
    (run, last)
}

/// Verify `sha` (reusing a settled receipt) and read it back; `None` when
/// a profile copy is not the pinned one.
pub(crate) fn verified(
    cx: &Context<'_>,
    stacks: &[String],
    sha: &str,
    appended: &mut Vec<u64>,
) -> Result<Verified, Fail> {
    let tree = tree_of(cx, sha)?;
    let ran = verify::probe(cx, sha, stacks)?;
    appended.extend(&ran.appended);
    if ran.timed_out {
        return Ok(Verified::TimedOut);
    }
    if !ran.bundle_ok {
        return Ok(Verified::BundleInvalid);
    }
    let records = verify::read_locked(cx.dir, cx.run)?;
    let (run, last) = run_of(cx, &records, sha, &tree, stacks);
    Ok(Verified::Ready(run, last))
}

pub(crate) fn probe_lock(cx: &Context<'_>) -> Result<Option<crate::store::RunLock>, Fail> {
    if let Some(dl) = cx.wait_budget.and_then(|b| b.borrow().strict_deadline()) {
        match cx.dir.try_lock_until(dl) {
            Ok(lock) => Ok(Some(lock)),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted || af_sandbox::interrupted() => {
                Err(("interrupted; nothing was recorded".into(), 130))
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => Ok(None),
            Err(e) => Err((format!("run lock: {e}"), 1)),
        }
    } else {
        crate::scope::lock_run_bounded(cx.dir, cx.run).map(Some)
    }
}

fn reason(m: &Missing) -> &'static str {
    match m {
        Missing::Baseline => "baseline",
        Missing::RedNotInRange => "red_not_in_range",
        Missing::RedTouchesOutsideClosure(_) => "red_touches_outside_closure",
        Missing::RedNotFailing => "red_not_failing",
        Missing::GreenNotPassing => "green_not_passing",
        Missing::ClosureChanged(_) => "closure_changed",
        Missing::NothingOutsideClosure => "nothing_outside_closure",
    }
}

/// Run the probe for the `test_first` invocation `invocation` at `head`
/// and append its `evidence.test_first` (the run lock is taken here, per
/// append, like the verify job).
pub fn probe(cx: &Context<'_>, invocation: &str, head: &str) -> Result<Probed, Fail> {
    let mut appended = Vec::new();
    let unrecorded = |appended: Vec<u64>, why: &str| Probed {
        appended,
        outcome: why.to_owned(),
        recorded: false,
        timed_out: false,
    };
    let timed_out_res = |appended: Vec<u64>| Probed {
        appended,
        outcome: "lock_held".to_owned(),
        recorded: false,
        timed_out: true,
    };
    let records = verify::read_locked(cx.dir, cx.run)?;
    let Some(base) = verify::base_oid(&records) else {
        return Ok(unrecorded(appended, "no_base"));
    };
    let Some((task, kind, ids)) = plan_task(cx, &records) else {
        return Ok(unrecorded(appended, "plan_unreadable"));
    };
    let stacks: Vec<String> = verify::pinned_stacks(&records)
        .into_iter()
        .map(|p| p.id)
        .collect();
    let Some(closure) = verify::test_closure(cx.dir, &records) else {
        return Ok(unrecorded(appended, "profile_copy_invalid"));
    };
    let spec: Vec<String> = records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::SpecBaselined(s) => Some(s.artifact_path.clone()),
            _ => None,
        })
        .collect();
    // 1. baseline: the task's base.
    let (base_run, _) = match verified(cx, &stacks, &base, &mut appended)? {
        Verified::Ready(run, seq) => (run, seq),
        Verified::BundleInvalid => return Ok(unrecorded(appended, "profile_copy_invalid")),
        Verified::TimedOut => return Ok(timed_out_res(appended)),
    };
    let mut why: Option<Missing> = tf::baseline(kind, &ids, &base_run).err();

    // 2. RED (`new`): first-parent commits of base..HEAD whose diff from the
    // base stays inside the closure, latest first, at most MAX_RED_PROBES.
    let mut red: Option<(String, Vec<(String, String)>)> = None;
    if kind == Kind::New {
        let range = format!("{base}..{head}");
        let chain = git(cx, &["rev-list", "--first-parent", &range])?;
        let mut candidates = Vec::new();
        for sha in String::from_utf8_lossy(&chain).lines() {
            if candidates.len() == MAX_RED_PROBES {
                break;
            }
            let diff = changed(cx, &base, sha, &spec)?;
            if !diff.is_empty() && diff.iter().all(|p| glob::any(&closure, p)) {
                candidates.push((sha.to_owned(), diff));
            }
        }
        let mut red_why = Missing::RedNotInRange;
        for (sha, diff) in candidates {
            let (run, _) = match verified(cx, &stacks, &sha, &mut appended)? {
                Verified::Ready(run, seq) => (run, seq),
                Verified::BundleInvalid => {
                    return Ok(unrecorded(appended, "profile_copy_invalid"));
                }
                Verified::TimedOut => return Ok(timed_out_res(appended)),
            };
            match tf::red(true, &diff, &closure, &run, &ids) {
                Ok(()) => {
                    red = Some((sha.clone(), closure_blobs(cx, &sha, &closure)?));
                    break;
                }
                Err(m) => red_why = m,
            }
        }
        if red.is_none() {
            why = why.or(Some(red_why));
        }
    }

    // 3. GREEN: HEAD's receipt, the closure unchanged since RED (`new`) or
    // the base (`repair`), something outside the closure changed.
    let (head_run, head_seq) = match verified(cx, &stacks, head, &mut appended)? {
        Verified::Ready(run, seq) => (run, seq),
        Verified::BundleInvalid => return Ok(unrecorded(appended, "profile_copy_invalid")),
        Verified::TimedOut => return Ok(timed_out_res(appended)),
    };
    let reference = match kind {
        Kind::New => red.as_ref().map(|(_, blobs)| blobs.clone()),
        Kind::Repair => Some(closure_blobs(cx, &base, &closure)?),
    };
    if let Some(reference) = &reference {
        let outside = changed(cx, &base, head, &spec)?
            .iter()
            .filter(|p| !glob::any(&closure, p))
            .count();
        let blobs = closure_blobs(cx, head, &closure)?;
        if let Err(m) = tf::green(&head_run, &ids, &blobs, reference, outside) {
            why = why.or(Some(m));
        }
    }
    let met = why.is_none();

    // 4. One `evidence.test_first` for this invocation.
    let red_value = red.as_ref().map(|(sha, blobs)| {
        let map: Map<String, Value> =
            af_core::sort::json_map(blobs.iter().map(|(p, b)| (p.clone(), json!(b))));
        json!({"sha": sha, "closure_blobs": map})
    });
    let payload = json!({
        "task": task,
        "node_invocation": invocation,
        "kind": if kind == Kind::New { "new" } else { "repair" },
        "test_ids": ids,
        "closure_digest": sha256_hex(&canonical(&json!(closure))),
        "baseline": {"sha": base,
                     "result": if kind == Kind::New { "absent" } else { "failed" }},
        "red": red_value,
        "green": {"sha": if met { head } else { "" }, "verify_seq": head_seq.unwrap_or(0)},
    });
    let Some(lock) = probe_lock(cx)? else {
        return Ok(timed_out_res(appended));
    };
    crate::scope::check_intent_under_lock(cx.dir, cx.common, cx.run, &lock)?;
    crate::scope::check_not_held(cx.common, cx.run)?;
    let records = verify::read_locked(cx.dir, cx.run)?;
    if crate::scope::is_run_paused(&records) {
        return Err((format!("run_not_live: run {} is paused", cx.run), 2));
    }
    // Still this invocation's turn (another call may have recorded it).
    if af_core::next::test_first_job(&records)
        .as_ref()
        .map(|(i, h)| (i.as_str(), h.as_str()))
        != Some((invocation, head))
    {
        return Ok(unrecorded(appended, "superseded"));
    }
    if verify::test_closure(cx.dir, &records).as_ref() != Some(&closure) {
        return Ok(unrecorded(appended, "profile_copy_invalid"));
    }
    appended.extend(verify::append_held(
        cx.dir,
        &lock,
        cx.run,
        vec![verify::rec("evidence.test_first", payload)],
        &[None],
    )?);
    drop(lock);
    Ok(Probed {
        appended,
        outcome: match &why {
            None => "green".to_owned(),
            Some(m) => format!("missing:{}", reason(m)),
        },
        recorded: true,
        timed_out: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};
    use std::process::Command;
    use std::time::{Duration, Instant};

    #[test]
    fn verified_propagates_lock_timeout_without_returning_incomplete_run() {
        let base = std::env::temp_dir().join(format!(
            "af-tf-timeout-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let leader = base.join("repo");
        std::fs::create_dir_all(&leader).unwrap();
        let git_out = |args: &[&str]| {
            let out = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@e"])
                .args(args)
                .current_dir(&leader)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}");
            String::from_utf8(out.stdout).unwrap().trim().to_owned()
        };
        git_out(&["init", "-q"]);
        std::fs::write(leader.join("f.txt"), "hi\n").unwrap();
        git_out(&["add", "f.txt"]);
        git_out(&["commit", "-q", "-m", "init"]);
        let sha = git_out(&["rev-parse", "HEAD"]);
        let common = leader.join(".git");
        let run = "0192f3a4-5b6c-7001-8000-0000000000e1";
        let run_dir = common.join("agent-flow/runs").join(run);
        std::fs::create_dir_all(&run_dir).unwrap();
        let mut genesis = serde_json::Map::new();
        genesis.insert("schema".into(), json!(1));
        genesis.insert("seq".into(), json!(1));
        genesis.insert("ts".into(), json!("2026-11-24T00:00:00Z"));
        genesis.insert("run".into(), json!(run));
        genesis.insert("type".into(), json!("run.created"));
        genesis.insert("actor".into(), json!({"kind": "controller"}));
        genesis.insert("prev_hash".into(), json!(af_core::GENESIS));
        genesis.insert(
            "payload".into(),
            json!({
                "kit_version": "2.0.0-alpha.2",
                "render_format": "1",
                "pricing_digest": "p",
                "prompt_protocol_digest": "pp",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": sha,
                "cost": {"coverage": "none"},
            }),
        );
        let h = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(
            genesis.clone(),
        )));
        genesis.insert("hash".into(), json!(h));
        let mut raw = af_core::ledger::canonical(&Value::Object(genesis));
        raw.push(b'\n');
        std::fs::write(run_dir.join("ledger.jsonl"), raw).unwrap();
        let dir = crate::store::RunDir::open(&common, run).unwrap();
        let holder = dir.lock().unwrap();

        let git_bin = Command::new("which")
            .arg("git")
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_else(|| "/usr/bin/git".to_owned());
        std::fs::write(common.join("agent-flow/gitconfig"), "").unwrap();
        let record = af_install::kitjson::KitRecord {
            value: json!({
                "toolchain": {"git": {"path": git_bin}},
            })
            .as_object()
            .unwrap()
            .clone(),
        };
        let ctl = crate::gitctl::Ctl::from_record(&record, &common).unwrap();
        let delegate = Cell::new(false);
        let budget = RefCell::new(crate::attach::WaitBudget::from_deadline(Some(
            Instant::now() - Duration::from_secs(1),
        )));
        let cx = Context {
            dir: &dir,
            run,
            leader: &leader,
            common: &common,
            ctl: &ctl,
            record: &record,
            delegate: &delegate,
            protect: Vec::new(),
            wait_budget: Some(&budget),
        };
        let mut appended = Vec::new();
        let res = verified(&cx, &["default".to_owned()], &sha, &mut appended).unwrap();
        assert!(matches!(res, Verified::TimedOut));
        assert!(appended.is_empty());
        assert!(probe_lock(&cx).unwrap().is_none());
        drop(holder);
        let _ = std::fs::remove_dir_all(&base);
    }
}
