//! `af status --summary` (design §6 `status --summary`, freeze sheet
//! post-Stage-C P4): the human done-evidence card of an ended run.
//!
//! A pure projection of the run's ledger: the facts bound to the run's last
//! judged sha (`run.done.sha`; for an abort, the last `evidence.tree.sha`),
//! as pointers and digests. Reviewer outputs and handoff bodies are never
//! included (#232); the worker's own statements are shown under `claims`.
//! Nothing is written.

use std::collections::BTreeMap;

use af_core::ledger::Record;
use af_core::record::{CostStatus, EdgeClass, Payload, VerifyResult};
use serde_json::{Value, json};

use crate::store::RunDir;

/// The most changed paths listed by name (the digest covers all of them).
const PATHS_SHOWN: usize = 50;

fn name<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

/// The card, or `None` when the run has not ended.
pub fn card(run: &str, records: &[Record]) -> Option<Value> {
    let dir = crate::lifecycle::here()
        .ok()
        .and_then(|w| RunDir::open(&w.common, run).ok());
    card_with_dir(run, records, dir.as_ref())
}

pub fn card_with_dir(run: &str, records: &[Record], dir: Option<&RunDir>) -> Option<Value> {
    let (outcome, done_sha) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::RunDone(d) => Some(("done", Some(d.sha.clone()))),
        Payload::RunAborted(_) => Some(("aborted", None)),
        _ => None,
    })?;
    let tree = records
        .iter()
        .rev()
        .filter_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some(t),
            _ => None,
        })
        .find(|t| done_sha.as_deref().is_none_or(|s| s == t.sha));
    let sha = done_sha.or_else(|| tree.map(|t| t.sha.clone()));
    let at = |s: &str| sha.as_deref() == Some(s);

    let mut verify: BTreeMap<String, Value> = BTreeMap::new();
    let mut observed: Vec<Value> = Vec::new();
    let mut review: BTreeMap<String, Value> = BTreeMap::new();
    let mut integrity = Value::Null;
    let mut tree_hash = tree.and_then(|t| t.tree_hash.clone());
    for r in records {
        match &r.payload {
            Payload::EvidenceVerify(v) if at(&v.sha) && v.result != VerifyResult::Incomplete => {
                tree_hash.get_or_insert_with(|| v.tree_hash.clone());
                let stack = v.stack_id.clone().unwrap_or_else(|| "default".into());
                verify.insert(
                    stack.clone(),
                    json!({"stack": stack, "result": name(&v.result), "flaky": v.flaky,
                           "receipt": v.receipt.as_ref().map(|x| json!({"sha256": x.sha256, "bytes": x.bytes}))}),
                );
                if let Some(d) = dir {
                    if let Ok(Some(bytes)) = d.read_in("verify", &format!("{}.json", r.seq)) {
                        if let Ok(receipt) = serde_json::from_slice::<Value>(&bytes) {
                            if let Some(gates) = receipt.get("gates").and_then(Value::as_array) {
                                for g in gates {
                                    if g.get("mode").and_then(Value::as_str) == Some("observe") {
                                        observed.push(json!({
                                            "gate": g.get("id").and_then(Value::as_str).unwrap_or(""),
                                            "outcome": g.get("outcome").and_then(Value::as_str).unwrap_or(""),
                                            "flaky": g.get("flaky").cloned().unwrap_or(Value::Null),
                                        }));
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Payload::EvidenceReview(v) if at(&v.sha) => {
                review.insert(
                    v.reviewer.clone(),
                    json!({"reviewer": v.reviewer, "verdict": name(&v.verdict),
                           "output": v.output.as_ref().map(|o| json!({"sha256": o.sha256, "bytes": o.bytes}))}),
                );
            }
            Payload::EvidenceIntegrity(v) if at(&v.sha) => {
                let flags: Vec<String> = name(&v.flags)
                    .as_object()
                    .map(|m| {
                        m.iter()
                            .filter(|(_, v)| !v.is_null())
                            .map(|(k, _)| k.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                integrity = json!({"ok": v.ok, "flags": flags});
            }
            _ => {}
        }
    }
    // Every criterion of the latest SPEC rev, settled the way `next()`
    // settles it (`criterion_receipt`): a controller `evidence.spec` at the
    // sha, or a manual approval of the item's digest (PR #87 Codex review —
    // `manual` items have no `evidence.spec`). `met: null` = not settled.
    let spec: Vec<Value> = af_core::next::spec_latest(records)
        .map(|(rev, items)| {
            items
                .iter()
                .map(|item| {
                    let met = af_core::next::criterion_receipt(records, item, rev, sha.as_deref())
                        .map(|(_, met)| met);
                    json!({"spec_id": item.spec_id, "met": met, "verifier": name(&item.verifier)})
                })
                .collect()
        })
        .unwrap_or_default();

    let mut opened: Vec<String> = Vec::new();
    let mut answered: Vec<String> = Vec::new();
    let (mut rework, mut revision) = (0u64, 0u64);
    let mut calls: BTreeMap<String, (CostStatus, Option<f64>)> = BTreeMap::new();
    let mut handoff = Value::Null;
    for r in records {
        match &r.payload {
            Payload::DecisionOpened(d) => opened.push(d.id.clone()),
            Payload::ApprovalUserDecision(a) => answered.push(a.decision_id.clone()),
            Payload::EdgeTaken(e) if e.class == EdgeClass::Rework => rework += 1,
            Payload::EdgeTaken(e) if e.class == EdgeClass::Revision => revision += 1,
            Payload::CostCall(c) => {
                calls.insert(c.call_id.clone(), (c.status, c.usd));
            }
            Payload::HandoffWritten(h) if h.valid => {
                handoff = json!({"handoff_sha256": h.sha256, "open_decisions": h.open_decisions});
            }
            _ => {}
        }
    }
    let open: Vec<&String> = opened.iter().filter(|d| !answered.contains(d)).collect();
    let unobserved = calls
        .values()
        .filter(|(status, usd)| *status == CostStatus::Incomplete || usd.is_none())
        .count();
    let usd = (unobserved == 0).then(|| calls.values().filter_map(|(_, u)| *u).sum::<f64>());

    let changed = tree.map_or(Value::Null, |t| {
        json!({"n": t.changed_paths.len(), "digest": t.changed_paths_digest,
               "truncated": t.changed_paths_truncated || t.changed_paths.len() > PATHS_SHOWN,
               "paths": t.changed_paths.iter().take(PATHS_SHOWN).collect::<Vec<_>>()})
    });
    Some(json!({"summary": {
        "schema": 1,
        "run": run,
        "outcome": outcome,
        "sha": sha,
        "tree_hash": tree_hash,
        "base_oid": tree.map(|t| t.diff.base_oid.clone()),
        "changed_paths": changed,
        "verify": verify.into_values().collect::<Vec<_>>(),
        "observed": observed,
        "review": review.into_values().collect::<Vec<_>>(),
        "spec": spec,
        "integrity": integrity,
        "decisions": {"opened": opened.len(), "answered": answered.len(), "open": open},
        "rounds": {"rework": rework, "revision": revision},
        "cost": {"calls": calls.len(), "usd": usd, "unobserved": unobserved},
        "claims": handoff,
    }}))
}
