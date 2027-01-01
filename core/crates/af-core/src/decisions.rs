//! Open decisions and the exit attestation (design §35 r1).
//!
//! A worker declares decisions in its handoff; `collect` records each new
//! id once as `decision.opened`, and only the recorder `af decision answer`
//! closes one (`approval.user_decision`, the latest per id is the answer).
//! Everything here reads ledger records only (INV-2): which decisions are
//! open, which blocking answer an exit must follow, and whether a clean
//! tree is attested by a handoff that states its open decisions.

use alloc::vec::Vec;

use crate::ledger::Record;
use crate::record::{ApprovalUserDecision, DecisionOpened, Payload, Seq};

/// §35 3: the handoff caps (the schema's `maxItems`/`maxLength`).
pub const OPEN_DECISIONS_MAX: usize = 4;
pub const QUESTION_MAX: usize = 512;
pub const OPTIONS_MAX: usize = 4;
pub const OPTION_MAX: usize = 128;
pub const REBUTTALS_MAX: usize = 6;
pub const REASON_MAX: usize = 512;
/// §35 6: an answer's text.
pub const ANSWER_TEXT_MAX: usize = 512;
/// §35 5: non-blocking decisions a run records at most (display only).
pub const NON_BLOCKING_PER_RUN_MAX: usize = 16;

/// Whether `id` is a decision id (`^[a-z0-9][a-z0-9_-]{0,31}$`).
pub fn valid_id(id: &str) -> bool {
    let b = id.as_bytes();
    !b.is_empty()
        && b.len() <= 32
        && (b[0].is_ascii_lowercase() || b[0].is_ascii_digit())
        && b.iter()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// Whether `r` is a finding reference `F<n>` (`^F[1-9][0-9]{0,2}$`).
pub fn valid_finding_ref(r: &str) -> bool {
    let b = r.as_bytes();
    b.len() >= 2
        && b.len() <= 4
        && b[0] == b'F'
        && (b'1'..=b'9').contains(&b[1])
        && b[2..].iter().all(u8::is_ascii_digit)
}

/// Every `decision.opened`, in seq order.
pub fn opened(records: &[Record]) -> Vec<(Seq, &DecisionOpened)> {
    records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::DecisionOpened(d) => Some((r.seq, d)),
            _ => None,
        })
        .collect()
}

pub type AnswerRow<'a> = (&'a str, Seq, &'a ApprovalUserDecision);

/// The latest answer per decision id.
pub fn answers(records: &[Record]) -> Vec<AnswerRow<'_>> {
    let mut out: Vec<AnswerRow<'_>> = Vec::new();
    for r in records {
        if let Payload::ApprovalUserDecision(a) = &r.payload {
            let key = a.decision_id.as_str();
            if let Some(slot) = out.iter_mut().find(|(id, _, _)| *id == key) {
                *slot = (key, r.seq, a);
            } else {
                out.push((key, r.seq, a));
            }
        }
    }
    out
}

/// The open (unanswered) blocking decisions: `(opened seq, id)`.
pub fn open_blocking(records: &[Record]) -> Vec<(Seq, &str)> {
    let answered = answers(records);
    opened(records)
        .into_iter()
        .filter(|(_, d)| d.blocking && !answered.iter().any(|(id, _, _)| *id == d.id.as_str()))
        .map(|(seq, d)| (seq, d.id.as_str()))
        .collect()
}

/// The open non-blocking decisions: `(opened seq, id)`.
pub fn open_non_blocking(records: &[Record]) -> Vec<(Seq, &str)> {
    let answered = answers(records);
    opened(records)
        .into_iter()
        .filter(|(_, d)| !d.blocking && !answered.iter().any(|(id, _, _)| *id == d.id.as_str()))
        .map(|(seq, d)| (seq, d.id.as_str()))
        .collect()
}

/// Blocking decisions the run opened in all (`decision_cap`, §35 5).
pub fn blocking_total(records: &[Record]) -> usize {
    opened(records).iter().filter(|(_, d)| d.blocking).count()
}

/// The seq of the latest answer to a blocking decision: an exit needs a
/// clean tree recorded after it (§35 5, review C2).
pub fn last_blocking_answer(records: &[Record]) -> Option<Seq> {
    let blocking: Vec<&str> = opened(records)
        .into_iter()
        .filter(|(_, d)| d.blocking)
        .map(|(_, d)| d.id.as_str())
        .collect();
    records
        .iter()
        .filter_map(|r| match &r.payload {
            Payload::ApprovalUserDecision(a) if blocking.contains(&a.decision_id.as_str()) => {
                Some(r.seq)
            }
            _ => None,
        })
        .max()
}

/// The valid `handoff.written` that attests `sha`: bound to it and stating
/// its open decisions explicitly (§35 4) — the latest such seq.
pub fn attested(records: &[Record], sha: &str) -> Option<Seq> {
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::HandoffWritten(h)
            if h.valid && h.binding_sha.as_deref() == Some(sha) && h.open_decisions.is_some() =>
        {
            Some(r.seq)
        }
        _ => None,
    })
}

/// The latest valid `handoff.written` bound to `sha` before `before`
/// (the reviewer's worker notes, §35 9): `(seq, sha256)`.
pub fn handoff_for<'a>(records: &'a [Record], sha: &str, before: Seq) -> Option<(Seq, &'a str)> {
    records
        .iter()
        .rev()
        .filter(|r| r.seq < before)
        .find_map(|r| match &r.payload {
            Payload::HandoffWritten(h) if h.valid && h.binding_sha.as_deref() == Some(sha) => {
                Some((r.seq, h.sha256.as_str()))
            }
            _ => None,
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_finding_refs_are_closed_words() {
        assert!(valid_id("d1") && valid_id("frozen-file_2") && !valid_id("D1") && !valid_id(""));
        assert!(!valid_id(&"a".repeat(33)) && valid_id(&"a".repeat(32)));
        assert!(valid_finding_ref("F1") && valid_finding_ref("F999"));
        assert!(
            !valid_finding_ref("F0") && !valid_finding_ref("F1000") && !valid_finding_ref("f1")
        );
        assert!(!valid_finding_ref("F2 the flag"));
    }
}
