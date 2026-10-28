//! `af replay --run <id>` (design §6, product-gaps G-P10): recompute the
//! Decision column from the first record and compare it with the recorded
//! `run.blocked` rows. Pure: ledger bytes in, report out.

use alloc::string::String;
use alloc::vec::Vec;
use serde::Serialize;

use crate::decision::{Blocked, Decision};
use crate::ledger::{ReadError, read};
use crate::next::{column, decide_read};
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
    let verdict = if checked.iter().any(|c| !c.matches) {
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
