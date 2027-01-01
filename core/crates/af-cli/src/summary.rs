//! `af status --summary` (design §6 `status --summary`, freeze sheet
//! post-Stage-C P4): the human done-evidence card of an ended run.
//!
//! A pure projection of the run's ledger: the facts bound to the run's last
//! judged sha (`run.done.sha`; for an abort, the last `evidence.tree.sha`),
//! as pointers and digests. Reviewer outputs and handoff bodies are never
//! included (#232); the worker's own statements are shown under `claims`.
//! Nothing is written.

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

    let upsert = |entries: &mut Vec<(String, Value)>, key: String, val: Value| {
        if let Some((_, slot)) = entries.iter_mut().find(|(k, _)| *k == key) {
            *slot = val;
        } else {
            entries.push((key, val));
        }
    };
    let mut verify: Vec<(String, Value)> = Vec::new();
    let mut observed_by_stack: Vec<(String, Vec<Value>)> = Vec::new();
    let mut review: Vec<(String, Value)> = Vec::new();
    let mut integrity = Value::Null;
    let mut tree_hash = tree.and_then(|t| t.tree_hash.clone());
    for r in records {
        match &r.payload {
            Payload::EvidenceVerify(v) if at(&v.sha) && v.result != VerifyResult::Incomplete => {
                tree_hash.get_or_insert_with(|| v.tree_hash.clone());
                let stack = v.stack_id.clone().unwrap_or_else(|| "default".into());
                upsert(
                    &mut verify,
                    stack.clone(),
                    json!({"stack": stack, "result": name(&v.result), "flaky": v.flaky,
                           "receipt": v.receipt.as_ref().map(|x| json!({"sha256": x.sha256, "bytes": x.bytes}))}),
                );
                let mut stack_observed: Vec<Value> = v.observed.iter().map(name).collect();
                if stack_observed.is_empty()
                    && let (Some(d), Some(pin)) = (dir, v.receipt.as_ref())
                    && let Ok(Some(bytes)) = d.read_in("verify", &format!("{}.json", r.seq))
                    && bytes.len() as u64 == pin.bytes
                    && af_core::ledger::sha256_hex(&bytes) == pin.sha256
                    && let Ok(receipt) = serde_json::from_slice::<Value>(&bytes)
                    && let Some(gates) = receipt.get("gates").and_then(Value::as_array)
                {
                    for g in gates {
                        if g.get("mode").and_then(Value::as_str) == Some("observe") {
                            let id = g.get("id").and_then(Value::as_str).unwrap_or("");
                            stack_observed.push(json!({
                                "gate": af_decl::profile::gate_display_id(id, true),
                                "outcome": g.get("outcome").and_then(Value::as_str).unwrap_or(""),
                                "flaky": g.get("flaky").cloned().unwrap_or(Value::Null),
                            }));
                        }
                    }
                }
                if let Some((_, slot)) = observed_by_stack.iter_mut().find(|(k, _)| *k == stack) {
                    *slot = stack_observed;
                } else {
                    observed_by_stack.push((stack, stack_observed));
                }
            }
            Payload::EvidenceReview(v) if at(&v.sha) => {
                upsert(
                    &mut review,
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
    type CallEntry = (String, (CostStatus, Option<f64>));
    let mut calls: Vec<CallEntry> = Vec::new();
    let mut handoff = Value::Null;
    for r in records {
        match &r.payload {
            Payload::DecisionOpened(d) => opened.push(d.id.clone()),
            Payload::ApprovalUserDecision(a) => answered.push(a.decision_id.clone()),
            Payload::EdgeTaken(e) if e.class == EdgeClass::Rework => rework += 1,
            Payload::EdgeTaken(e) if e.class == EdgeClass::Revision => revision += 1,
            Payload::CostCall(c) => {
                if let Some((_, slot)) = calls.iter_mut().find(|(k, _)| *k == c.call_id) {
                    *slot = (c.status, c.usd);
                } else {
                    calls.push((c.call_id.clone(), (c.status, c.usd)));
                }
            }
            Payload::HandoffWritten(h) if h.valid => {
                handoff = json!({"handoff_sha256": h.sha256, "open_decisions": h.open_decisions});
            }
            _ => {}
        }
    }
    af_core::sort::by(&mut verify, &mut |a, b| a.0.cmp(&b.0));
    af_core::sort::by(&mut observed_by_stack, &mut |a, b| a.0.cmp(&b.0));
    af_core::sort::by(&mut review, &mut |a, b| a.0.cmp(&b.0));
    af_core::sort::by(&mut calls, &mut |a, b| a.0.cmp(&b.0));
    let open: Vec<&String> = opened.iter().filter(|d| !answered.contains(d)).collect();
    let unobserved = calls
        .iter()
        .filter(|(_, (status, usd))| *status == CostStatus::Incomplete || usd.is_none())
        .count();
    let usd = (unobserved == 0).then(|| calls.iter().filter_map(|(_, (_, u))| *u).sum::<f64>());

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
        "verify": verify.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "observed": observed_by_stack.into_iter().flat_map(|(_, v)| v).collect::<Vec<_>>(),
        "review": review.into_iter().map(|(_, v)| v).collect::<Vec<_>>(),
        "spec": spec,
        "integrity": integrity,
        "decisions": {"opened": opened.len(), "answered": answered.len(), "open": open},
        "rounds": {"rework": rework, "revision": revision},
        "cost": {"calls": calls.len(), "usd": usd, "unobserved": unobserved},
        "claims": handoff,
    }}))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_record(seq: u64, payload: Payload) -> Record {
        let kind = match &payload {
            Payload::RunDone(_) => "run.done",
            Payload::EvidenceVerify(_) => "evidence.verify",
            _ => "other",
        }
        .to_owned();
        Record {
            seq,
            ts: "2026-11-22T00:00:00Z".to_owned(),
            kind,
            task: None,
            attempt: None,
            actor: serde_json::from_value(json!({"kind": "controller"})).unwrap(),
            payload,
            hash: String::new(),
        }
    }

    #[test]
    fn summary_uses_observed_ledger_results_without_receipts() {
        let run = "0192f3a4-5b6c-7000-8000-000000000010";
        let sha = "a".repeat(40);
        let observed = json!([{"gate": "e2e", "outcome": "fail", "flaky": null}]);
        let verify = serde_json::from_value(json!({
            "sha": sha,
            "tree_hash": "b".repeat(40),
            "result": "green",
            "flaky": false,
            "observed": observed,
        }))
        .unwrap();
        let records = [
            test_record(2, Payload::EvidenceVerify(verify)),
            test_record(
                3,
                Payload::RunDone(af_core::record::RunDone {
                    sha,
                    disposition: None,
                }),
            ),
        ];
        let summary = card_with_dir(run, &records, None).unwrap();
        assert_eq!(summary["summary"]["observed"], observed);
    }

    #[test]
    fn observed_summary_projects_contract_fields_from_latest_pinned_receipts() {
        let base = std::env::temp_dir().join(format!("af-summary-obs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        let common = base.join(".git");
        std::fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7000-8000-000000000010";
        let dir = RunDir::create(&common, run).unwrap();
        let lock = dir.lock_timeout(std::time::Duration::from_secs(1)).unwrap();
        let sha = "a".repeat(40);

        let r1 = serde_json::to_vec(&json!({
            "gates": [
                {"id": "old-obs", "mode": "observe", "outcome": "fail", "flaky": null}
            ]
        }))
        .unwrap();
        let r2 = serde_json::to_vec(&json!({
            "gates": [
                {"id": "unit", "mode": "enforce", "outcome": "green", "flaky": false},
                {"id": "e2e", "mode": "observe", "outcome": "fail", "flaky": null},
                {"id": "token=k30-synthetic-summary", "mode": "observe", "outcome": "green", "flaky": null}
            ]
        }))
        .unwrap();
        let r3 = serde_json::to_vec(&json!({
            "gates": [
                {"id": "tampered", "mode": "observe", "outcome": "green", "flaky": null}
            ]
        }))
        .unwrap();
        dir.write_in(&lock, "verify", "2.json", &r1).unwrap();
        dir.write_in(&lock, "verify", "3.json", &r2).unwrap();
        dir.write_in(&lock, "verify", "4.json", &r3).unwrap();
        drop(lock);

        let records = vec![
            test_record(
                2,
                Payload::EvidenceVerify(af_core::record::EvidenceVerify {
                    sha: sha.clone(),
                    tree_hash: "b".repeat(40),
                    result: VerifyResult::Fail,
                    reason: None,
                    stack_id: Some("web".to_owned()),
                    flaky: false,
                    rerun_seq: None,
                    observed: Vec::new(),
                    receipt: Some(af_core::record::ReceiptRef {
                        sha256: af_core::ledger::sha256_hex(&r1),
                        bytes: r1.len() as u64,
                    }),
                }),
            ),
            test_record(
                3,
                Payload::EvidenceVerify(af_core::record::EvidenceVerify {
                    sha: sha.clone(),
                    tree_hash: "b".repeat(40),
                    result: VerifyResult::Green,
                    reason: None,
                    stack_id: Some("web".to_owned()),
                    flaky: false,
                    rerun_seq: None,
                    observed: Vec::new(),
                    receipt: Some(af_core::record::ReceiptRef {
                        sha256: af_core::ledger::sha256_hex(&r2),
                        bytes: r2.len() as u64,
                    }),
                }),
            ),
            test_record(
                4,
                Payload::EvidenceVerify(af_core::record::EvidenceVerify {
                    sha: sha.clone(),
                    tree_hash: "b".repeat(40),
                    result: VerifyResult::Green,
                    reason: None,
                    stack_id: Some("api".to_owned()),
                    flaky: false,
                    rerun_seq: None,
                    observed: Vec::new(),
                    receipt: Some(af_core::record::ReceiptRef {
                        sha256: "0".repeat(64),
                        bytes: r3.len() as u64,
                    }),
                }),
            ),
            test_record(
                5,
                Payload::RunDone(af_core::record::RunDone {
                    sha: sha.clone(),
                    disposition: None,
                }),
            ),
        ];

        let summary = card_with_dir(run, &records, Some(&dir)).unwrap();
        let observed = summary["summary"]["observed"].as_array().unwrap();
        assert_eq!(
            observed,
            &[
                json!({"gate": "e2e", "outcome": "fail", "flaky": null}),
                json!({"gate": "<redacted:secret_shaped>", "outcome": "green", "flaky": null}),
            ]
        );
        let _ = std::fs::remove_dir_all(&base);
    }
}
