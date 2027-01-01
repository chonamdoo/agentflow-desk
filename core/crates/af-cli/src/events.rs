//! `af-events/1` — the derived event stream of a run ledger (design §12
//! `events.jsonl`, §32.x feat/1b-observability 2, G-P19 OTel correlation).
//!
//! A pure function of the ledger records: `trace_id` is the run id without
//! dashes (the 16-byte W3C/OTel trace id, §12 `trace_id=run_id`), span ids
//! are `sha256("af-span/1\0" + run + "\0" + key)[..16]` for the keys `run`,
//! `invocation:<id>`, `attempt:<task|->:<n>` and `command:<seq>`, and the
//! attributes are a closed set of ids, enums and seqs — never a payload's
//! free strings, argv or paths. Nothing here is written to a file; `af
//! status --watch --events` prints it.

use af_core::ledger::{Record, sha256_hex};
use af_core::record::Payload;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const SCHEMA: &str = "af-events/1";

/// The OTel trace id of a run: its UUIDv7 without dashes.
pub fn trace_id(run: &str) -> String {
    run.replace('-', "")
}

/// The span id of `key` in `run`.
pub fn span_id(run: &str, key: &str) -> String {
    let mut bytes = b"af-span/1\0".to_vec();
    bytes.extend_from_slice(run.as_bytes());
    bytes.push(0);
    bytes.extend_from_slice(key.as_bytes());
    sha256_hex(&bytes)[..16].to_owned()
}

/// One event per record, in ledger order.
pub fn derive(run: &str, records: &[Record]) -> Vec<Value> {
    let trace = trace_id(run);
    let root = span_id(run, "run");
    let mut current: Option<String> = None;
    let mut node_of: BTreeMap<String, String> = BTreeMap::new();
    let mut out = Vec::with_capacity(records.len());
    for record in records {
        if let Payload::NodeEntered(n) = &record.payload {
            current = Some(n.invocation.clone());
            node_of.insert(n.invocation.clone(), n.path.clone());
        }
        // `edge.taken` is the last event of the invocation it leaves.
        let inv = match &record.payload {
            Payload::EdgeTaken(e) => Some(e.from_invocation.clone()),
            _ => current.clone(),
        };
        let inv_span = inv
            .as_ref()
            .map(|i| span_id(run, &format!("invocation:{i}")));
        let attempt_span = record.attempt.map(|n| {
            span_id(
                run,
                &format!("attempt:{}:{n}", record.task.as_deref().unwrap_or("-")),
            )
        });
        let (kind, span, parent) = if matches!(record.payload, Payload::EvidenceCommand(_)) {
            let parent = attempt_span
                .clone()
                .or_else(|| inv_span.clone())
                .unwrap_or_else(|| root.clone());
            (
                "command",
                span_id(run, &format!("command:{}", record.seq)),
                Some(parent),
            )
        } else if let Some(span) = attempt_span {
            (
                "attempt",
                span,
                Some(inv_span.clone().unwrap_or_else(|| root.clone())),
            )
        } else if let Some(span) = inv_span {
            ("invocation", span, Some(root.clone()))
        } else {
            ("run", root.clone(), None)
        };
        let mut attrs = Map::new();
        attrs.insert("agent_flow.run_id".into(), json!(run));
        attrs.insert("agent_flow.seq".into(), json!(record.seq));
        attrs.insert("agent_flow.record.hash".into(), json!(record.hash));
        attrs.insert("agent_flow.span.kind".into(), json!(kind));
        attrs.insert("agent_flow.actor.kind".into(), json!(record.actor.kind));
        if let Some(i) = &inv {
            attrs.insert("agent_flow.invocation".into(), json!(i));
            if let Some(path) = node_of.get(i) {
                attrs.insert("agent_flow.node".into(), json!(path));
            }
        }
        if let Some(task) = &record.task {
            attrs.insert("agent_flow.task".into(), json!(task));
        }
        if let Some(n) = record.attempt {
            attrs.insert("agent_flow.attempt".into(), json!(n));
        }
        if let Some(host) = &record.actor.host {
            attrs.insert("agent_flow.host".into(), json!(host));
        }
        // The key Claude Code's OTel metrics and events carry (G-P19 join).
        if let Some(session) = &record.actor.session_id {
            attrs.insert("session.id".into(), json!(session));
        }
        match &record.payload {
            Payload::CostCall(c) => {
                attrs.insert("agent_flow.call_id".into(), json!(c.call_id));
            }
            Payload::ProviderError(p) => {
                attrs.insert("agent_flow.call_id".into(), json!(p.call_id));
            }
            Payload::EdgeTaken(e) => {
                attrs.insert("agent_flow.edge.key".into(), json!(e.key));
                attrs.insert("agent_flow.edge.class".into(), json!(e.class));
                attrs.insert(
                    "agent_flow.edge.to_invocation".into(),
                    json!(e.to_invocation),
                );
            }
            _ => {}
        }
        out.push(json!({
            "schema": SCHEMA,
            "trace_id": trace,
            "span_id": span,
            "parent_span_id": parent,
            "name": record.kind,
            "time": record.ts,
            "attributes": attrs,
        }));
        if let Payload::EdgeTaken(e) = &record.payload {
            current = Some(e.to_invocation.clone());
            node_of
                .entry(e.to_invocation.clone())
                .or_insert_with(|| e.to_path.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(seq: u64, kind: &str, attempt: Option<u64>, payload: Payload) -> Record {
        Record {
            seq,
            ts: "2026-10-27T00:00:00Z".into(),
            kind: kind.into(),
            task: attempt.map(|_| "t1".to_owned()),
            attempt,
            actor: serde_json::from_value(json!({"kind": "controller"})).unwrap(),
            payload,
            hash: format!("{seq:064}"),
        }
    }

    #[test]
    fn spans_follow_invocations_attempts_and_commands() {
        let run = "0192f3a4-5b6c-7001-8000-000000000001";
        let entered = serde_json::from_value(json!({"invocation": "i1", "path": "work",
            "kind": "agent_step", "scope": "run", "cause": "start", "inputs": {}}))
        .unwrap();
        let reserved = serde_json::from_value(
            json!({"task": "t1", "attempt": 1, "nonce": "n", "cause": "initial"}),
        )
        .unwrap();
        let edge = serde_json::from_value(json!({"from_invocation": "i1", "key": "exited",
            "facts": [], "to_path": "verify", "to_invocation": "i2", "class": "forward",
            "inputs": {}, "kit_version": "x"}))
        .unwrap();
        let records = vec![
            rec(1, "node.entered", None, Payload::NodeEntered(entered)),
            rec(
                2,
                "attempt.reserved",
                Some(1),
                Payload::AttemptReserved(reserved),
            ),
            rec(3, "edge.taken", None, Payload::EdgeTaken(edge)),
            rec(
                4,
                "fan_out.joined",
                None,
                Payload::FanOutJoined(af_core::record::Empty {}),
            ),
        ];
        let events = derive(run, &records);
        assert_eq!(events.len(), 4);
        let inv1 = span_id(run, "invocation:i1");
        assert_eq!(events[0]["span_id"], json!(inv1));
        assert_eq!(events[0]["parent_span_id"], json!(span_id(run, "run")));
        assert_eq!(events[1]["span_id"], json!(span_id(run, "attempt:t1:1")));
        assert_eq!(events[1]["parent_span_id"], json!(inv1));
        // edge.taken closes the invocation it leaves; the next record is in the target.
        assert_eq!(events[2]["span_id"], json!(inv1));
        assert_eq!(
            events[2]["attributes"]["agent_flow.edge.class"],
            json!("forward")
        );
        assert_eq!(events[3]["span_id"], json!(span_id(run, "invocation:i2")));
        assert_eq!(events[3]["attributes"]["agent_flow.node"], json!("verify"));
        assert_eq!(
            events[0]["trace_id"],
            json!("0192f3a45b6c70018000000000000001")
        );
        assert_eq!(derive(run, &records), events);
        for e in &events {
            for key in e["attributes"].as_object().unwrap().keys() {
                assert!(
                    key == "session.id" || key.starts_with("agent_flow."),
                    "{key}"
                );
            }
        }
    }
}
