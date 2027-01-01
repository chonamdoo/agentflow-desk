//! `af replay --run <id>` (design §6, product-gaps G-P10): recompute the
//! Decision column from the first record and compare it with the recorded
//! `run.blocked` and `edge.taken` columns (INV-2's user surface). Pure:
//! ledger bytes in, report out.

use alloc::string::String;
use alloc::vec::Vec;
use serde::Serialize;

use crate::decision::{Blocked, Decision};
use crate::ledger::{ReadError, read};
use crate::next::{EdgePlan, Effect, State, column, decide_read, recorded_edge, same_edge};
use crate::record::{Payload, Seq};

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Row {
    pub seq: Seq,
    #[serde(rename = "type")]
    pub kind: String,
    /// The Decision after this record.
    pub decision: Decision,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Check {
    /// The `run.blocked` record.
    pub seq: Seq,
    pub recorded: Decision,
    /// The Decision of the prefix before that record.
    pub recomputed: Decision,
    #[serde(rename = "match")]
    pub matches: bool,
}

/// One `edge.taken` row: the recorded transition against the one the
/// interpreter plans for the prefix before it.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct EdgeCheck {
    pub seq: Seq,
    pub recorded: EdgePlan,
    /// `null`: the prefix's Decision was not `advance`.
    pub recomputed: Option<EdgePlan>,
    pub decision: Decision,
    #[serde(rename = "match")]
    pub matches: bool,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    LedgerCorrupt,
    SchemaAhead,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ErrorInfo {
    pub line: usize,
    pub kind: ErrorKind,
    pub detail: String,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Every recorded row equals the recomputed Decision.
    Reproduced,
    /// At least one recorded row differs.
    Diverged,
    /// The ledger could not be read to its end.
    Unverifiable,
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Report {
    pub run: String,
    /// Records in the valid prefix.
    pub records: usize,
    pub rows: Vec<Row>,
    pub checked: Vec<Check>,
    /// The `edge.taken` column.
    pub edges: Vec<EdgeCheck>,
    #[serde(rename = "final")]
    pub final_decision: Decision,
    pub error: Option<ErrorInfo>,
    pub verdict: Verdict,
    pub kit_version: KitVersions,
}

/// The kit running the replay and the kit `run.created` pinned (§6, v2.10).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct KitVersions {
    pub running: String,
    pub pinned: Option<String>,
}

/// The digest of a report's Decision columns — `{rows, checked, edges,
/// final}` as sorted compact JSON (§32.x `feat/1b-export`): what an export
/// testifies about its run without carrying the ledger text, and what
/// `af replay --run`·`--export` print to compare against it.
pub fn decisions_digest(report: &Report) -> String {
    let mut columns = serde_json::Map::new();
    let value = |v: serde_json::Result<serde_json::Value>| v.expect("a report serialises");
    columns.insert("rows".into(), value(serde_json::to_value(&report.rows)));
    columns.insert(
        "checked".into(),
        value(serde_json::to_value(&report.checked)),
    );
    columns.insert("edges".into(), value(serde_json::to_value(&report.edges)));
    columns.insert(
        "final".into(),
        value(serde_json::to_value(&report.final_decision)),
    );
    crate::ledger::sha256_hex(&crate::ledger::canonical(&serde_json::Value::Object(
        columns,
    )))
}

/// Replay the ledger bytes of `run` with the kit whose version is `running`.
pub fn replay(bytes: &[u8], run: &str, running: &str) -> Report {
    let read = read(bytes, run);
    let records = &read.ledger.records;
    let decisions = column(records);

    let rows = records
        .iter()
        .zip(&decisions)
        .map(|(record, decision)| Row {
            seq: record.seq,
            kind: record.kind.clone(),
            decision: decision.clone(),
        })
        .collect();

    let mut checked = Vec::new();
    for (index, record) in records.iter().enumerate() {
        if let Payload::RunBlocked(blocked) = &record.payload {
            let recorded = Decision::Blocked(blocked.clone());
            let recomputed = match index.checked_sub(1) {
                Some(previous) => decisions[previous].clone(),
                None => Decision::Blocked(Blocked::LedgerCorrupt),
            };
            checked.push(Check {
                seq: record.seq,
                matches: recorded == recomputed,
                recorded,
                recomputed,
            });
        }
    }

    let mut edges = Vec::new();
    let mut state = State::default();
    for record in records {
        if let Payload::EdgeTaken(_) = &record.payload {
            let from = state.active().map(|i| i.path.clone()).unwrap_or_default();
            let recorded = recorded_edge(record, &from).expect("an edge.taken record");
            let next = state.next_step();
            let recomputed = match next.effect {
                Effect::Edge { edge, .. } => Some(edge),
                _ => None,
            };
            edges.push(EdgeCheck {
                seq: record.seq,
                matches: recomputed.as_ref().is_some_and(|p| same_edge(p, &recorded)),
                recorded,
                recomputed,
                decision: next.decision,
            });
        }
        state.apply(record);
    }

    let error = read.error.as_ref().map(|error| match error {
        ReadError::Corrupt { line, detail } => ErrorInfo {
            line: *line,
            kind: ErrorKind::LedgerCorrupt,
            detail: detail.clone(),
        },
        ReadError::SchemaAhead { line, schema } => ErrorInfo {
            line: *line,
            kind: ErrorKind::SchemaAhead,
            detail: alloc::format!("schema {schema}"),
        },
    });
    let verdict = if checked.iter().any(|c| !c.matches) || edges.iter().any(|e| !e.matches) {
        Verdict::Diverged
    } else if error.is_some() {
        Verdict::Unverifiable
    } else {
        Verdict::Reproduced
    };
    Report {
        run: run.into(),
        records: records.len(),
        rows,
        checked,
        edges,
        final_decision: decide_read(&read),
        error,
        verdict,
        kit_version: KitVersions {
            running: running.into(),
            pinned: records.first().and_then(|r| match &r.payload {
                Payload::RunCreated(created) => Some(created.kit_version.clone()),
                _ => None,
            }),
        },
    }
}
