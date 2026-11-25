//! The controller contract probe of a `contract` node (proposal
//! `docs/design/proposals/refactor-contract-graph.md` §3.2).
//!
//! `continue` calls [`probe`] when the active invocation is a `contract`
//! node without a bound `evidence.contract`. Every judgement input is a
//! controller observation: the verify receipts of the task's base and of
//! HEAD (the same pinned gates, sandbox and provisioning as the verify job,
//! `verify::probe`, reusing a settled receipt of the same sha), the
//! `test_closure` blobs at both shas and the diff between them. The judge
//! is `af_evidence::contract`.
//!
//! Exactly one `evidence.contract` is appended per probe. The interpreter
//! routes `held` only when `broken` is empty and `head.sha` is HEAD.

use af_core::ledger::{Record, canonical, sha256_hex};
use af_core::record::Payload;
use af_evidence::contract::{self as ct, Broken};
use af_evidence::glob;
use serde_json::json;

use crate::test_first::{Verified, changed, closure_blobs, probe_lock, verified};
use crate::verify::{self, Context};

type Fail = (String, u8);

/// What [`probe`] did.
pub struct Probed {
    /// The seqs this call appended.
    pub appended: Vec<u64>,
    /// `held`, `broken:<codes>`, or why nothing was recorded.
    pub outcome: String,
    /// Whether an `evidence.contract` was appended.
    pub recorded: bool,
    pub timed_out: bool,
}

/// The one task of the latest validated plan rev (`max_tasks: 1`).
fn plan_task(records: &[Record]) -> Option<String> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(v) => v.tasks.first().map(|t| t.task_id.clone()),
        _ => None,
    })
}

/// Run the probe for the `contract` invocation `invocation` at `head` and
/// append its `evidence.contract` (the run lock is taken here, per append,
/// like the verify job).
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
    let Some(task) = plan_task(&records) else {
        return Ok(unrecorded(appended, "plan_unreadable"));
    };
    let stacks: Vec<String> = verify::pinned_stacks(&records)
        .into_iter()
        .map(|p| p.id)
        .collect();
    let Some(closure) = verify::test_closure(cx.dir, &records) else {
        return Ok(unrecorded(appended, "profile_copy_invalid"));
    };
    // The run's spec artifact is a controller-pinned file the worker
    // commits (§9 R11 D-R14): never the refactor itself.
    let spec: Vec<String> = records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::SpecBaselined(s) => Some(s.artifact_path.clone()),
            _ => None,
        })
        .collect();
    // 1. The base and 2. HEAD, on the verify job's path.
    let (base_run, base_seq) = match verified(cx, &stacks, &base, &mut appended)? {
        Verified::Ready(run, seq) => (run, seq),
        Verified::BundleInvalid => return Ok(unrecorded(appended, "profile_copy_invalid")),
        Verified::TimedOut => return Ok(timed_out_res(appended)),
    };
    let (head_run, head_seq) = match verified(cx, &stacks, head, &mut appended)? {
        Verified::Ready(run, seq) => (run, seq),
        Verified::BundleInvalid => return Ok(unrecorded(appended, "profile_copy_invalid")),
        Verified::TimedOut => return Ok(timed_out_res(appended)),
    };
    // 3. The closure blobs and 5. the change outside the closure.
    let base_blobs = closure_blobs(cx, &base, &closure)?;
    let head_blobs = closure_blobs(cx, head, &closure)?;
    let outside = changed(cx, &base, head, &spec)?
        .iter()
        .filter(|p| !glob::any(&closure, p))
        .count();
    // 4. (inside the judge) every base-passing case passed at HEAD.
    let broken = ct::judge(&base_run, &head_run, &base_blobs, &head_blobs, outside);
    let base_cases = ct::passed(&base_run).len();
    let cases_lost = broken
        .iter()
        .find_map(|b| match b {
            Broken::CasesLost(lost) => Some(lost.len()),
            _ => None,
        })
        .unwrap_or(0);
    let codes: Vec<&str> = broken.iter().map(Broken::code).collect();
    let payload = json!({
        "task": task,
        "node_invocation": invocation,
        "closure_digest": sha256_hex(&canonical(&json!(closure))),
        "base": {"sha": base, "verify_seq": base_seq.unwrap_or(0)},
        "head": {"sha": head, "verify_seq": head_seq.unwrap_or(0)},
        "base_cases": base_cases,
        "cases_lost": cases_lost,
        "broken": codes,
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
    if af_core::next::contract_job(&records)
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
        vec![verify::rec("evidence.contract", payload)],
        &[None],
    )?);
    drop(lock);
    Ok(Probed {
        appended,
        outcome: if codes.is_empty() {
            "held".to_owned()
        } else {
            format!("broken:{}", codes.join(","))
        },
        recorded: true,
        timed_out: false,
    })
}
