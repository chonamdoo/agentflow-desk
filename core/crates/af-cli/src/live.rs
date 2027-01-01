//! The live state block of 1b `session-render` (design §32.x
//! `feat/1b-hooks-3`, §8.3 R11 (4), G-P16).
//!
//! After a compaction or a resume the owner session gets the render as it
//! was emitted and, behind it, this block rebuilt from the ledger now: where
//! the run stands, what it waits on (the `status` detail — a pending SPEC
//! delta, an open decision, the exit attestation), what is allowed now, the
//! next command and, when the agent wrote one after the render, its latest
//! handoff checkpoint as a data block. Nothing here is a permission: the
//! checkpoint is data (§8.3), the allowed verbs are the ones the rules
//! already name.

use af_core::graph::Kind;
use af_core::ledger::{Record, sha256_hex};
use af_core::record::Payload;
use af_core::{Decision, WaitOn};
use serde_json::Value;

use crate::store::RunDir;

pub const OPEN: &str = "<<<af live-state>>>";
pub const CLOSE: &str = "<<<end af live-state>>>";
/// The most bytes the whole block takes (design §32.x `feat/1b-hooks-3`).
pub const LIVE_STATE_MAX: usize = 2048;
const DETAIL_MAX: usize = 600;
const CHECKPOINT_MAX: usize = 1024;
const RECOVERY: &str = "recovery (`af status`, `af continue`, `af abort`) always works";

pub const PROMPT_OPEN: &str = "<<<af prompt-context>>>";
pub const PROMPT_CLOSE: &str = "<<<end af prompt-context>>>";
/// The most bytes the 1b `prompt-context` block takes (design §32.x
/// `feat/1b-prompt-context`).
pub const PROMPT_CONTEXT_MAX: usize = 1024;

fn cut(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max.saturating_sub('…'.len_utf8());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", &text[..end])
}

fn one_line(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

fn decision_word(decision: &Decision) -> String {
    serde_json::to_value(decision)
        .ok()
        .and_then(|v| v["decision"].as_str().map(str::to_owned))
        .unwrap_or_else(|| "-".to_owned())
}

fn allowed(decision: &Decision, kind: Option<Kind>, ws: &str) -> String {
    let resume = format!("`af continue --worktree {ws}`");
    let status = format!("`af status --worktree {ws}`");
    match decision {
        Decision::Render if kind == Some(Kind::Plan) => {
            format!("`af plan schema`; `af plan submit <file>`; {resume}")
        }
        Decision::Render => {
            format!("edit and commit in {ws}; write the handoff (`af handoff schema`); {resume}")
        }
        Decision::Spawn
        | Decision::Verify { .. }
        | Decision::Probe
        | Decision::Review
        | Decision::Merge
        | Decision::Advance { .. } => format!("{resume} (the controller step runs there)"),
        Decision::Wait {
            on: WaitOn::SpecDeltaPending | WaitOn::UserDecisionPending,
        } => format!("ask the user (detail); record only their answer; {status}; `af abort`"),
        Decision::Wait {
            on: WaitOn::HandoffPending,
        } => format!("write the handoff (detail); {resume}"),
        Decision::Wait {
            on: WaitOn::SkillReadPending,
        } => format!("read required index-mode skill files in full (detail); {resume}"),
        _ => format!("{status} (reason and recovery); `af abort`"),
    }
}

/// The latest valid checkpoint of the latest attempt recorded after that
/// attempt's latest render: `<handoff …>` lines, or the unavailable line.
fn checkpoint(dir: &RunDir, records: &[Record]) -> Option<String> {
    let attempt = af_boundary::binding::session_latest(records).attempt;
    let rendered = records
        .iter()
        .rev()
        .find(|r| matches!(&r.payload, Payload::RenderEmitted(e) if e.attempt == Some(attempt)))
        .map_or(0, |r| r.seq);
    let (seq, written) = records.iter().rev().find_map(|r| match &r.payload {
        Payload::HandoffWritten(h) if h.valid && r.attempt == Some(attempt) && r.seq > rendered => {
            Some((r.seq, h))
        }
        _ => None,
    })?;
    let bytes = match dir.read_in("handoff", &format!("{}.json", written.sha256)) {
        Ok(Some(bytes)) => bytes,
        _ => return Some("checkpoint unavailable (missing)\n".to_owned()),
    };
    if sha256_hex(&bytes) != written.sha256 {
        return Some("checkpoint unavailable (changed)\n".to_owned());
    }
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return Some("checkpoint unavailable (changed)\n".to_owned());
    };
    let body = af_core::render::block_body;
    let mut lines = String::new();
    if let Some(objective) = value["objective"].as_str() {
        lines.push_str(&format!("objective: {}\n", body(&one_line(objective))));
    }
    for item in value["remaining_criteria"].as_array().into_iter().flatten() {
        if let Some(s) = item.as_str() {
            lines.push_str(&format!("remaining: {}\n", body(&one_line(s))));
        }
    }
    for d in value["decisions"].as_array().into_iter().flatten() {
        if d["status"] == "accepted"
            && let Some(s) = d["text"].as_str()
        {
            lines.push_str(&format!("decision: {}\n", body(&one_line(s))));
        }
    }
    let mut lines = cut(&lines, CHECKPOINT_MAX);
    if !lines.ends_with('\n') {
        lines.push('\n');
    }
    Some(format!(
        "{}\n<handoff source=\"agent\" attempt=\"{attempt}\" checkpoint_seq=\"{}\" seq=\"{seq}\">\n{lines}</handoff>\n",
        af_core::render::DATA_RULE,
        written.checkpoint_seq
    ))
}

/// The block for run `run` with its int ws `ws` (design §32.x
/// `feat/1b-hooks-3`), at most [`LIVE_STATE_MAX`] bytes.
pub fn block(dir: &RunDir, run: &str, ws: &str, records: &[Record]) -> String {
    let state = af_core::next::fold(records);
    let decision = state.decide();
    let inv = state.active();
    let kind = inv.and_then(|i| Some(state.graph()?.node(&i.path)?.kind));
    let spec_rev = af_core::next::spec_latest(records).map(|(r, _)| r);
    let plan_rev = records.iter().rev().find_map(|r| match &r.payload {
        Payload::PlanValidated(p) => Some(p.rev),
        _ => None,
    });
    let attempt =
        af_core::next::session_reserved(records).map(|a| format!("{}/{}", a.task, a.attempt));
    let dash = |v: Option<u64>| v.map_or_else(|| "-".to_owned(), |n| n.to_string());
    let reason = crate::project::reason_word(&decision)
        .map(|r| format!(" ({r})"))
        .unwrap_or_default();
    let mut out = format!(
        "{OPEN}\n(the run's state now — the render above, if any, is as of its emission; this block was rebuilt from the run's ledger when this session started)\n\
         run {run} · node {} ({}) · spec rev {} · plan rev {} · attempt {} · decision {}{reason}\n",
        inv.map_or("-", |i| i.path.as_str()),
        crate::project::phase(records, &decision),
        dash(spec_rev),
        dash(plan_rev),
        attempt.as_deref().unwrap_or("-"),
        decision_word(&decision),
    );
    let detail = crate::project::decision_own_detail(run, ws, records, &decision);
    if let Some(detail) = &detail {
        out.push_str(&format!("detail: {}\n", cut(&one_line(detail), DETAIL_MAX)));
    }
    // R11: a SPEC delta the user has not confirmed holds the run's exit even
    // while the node still renders (the decision is not a wait yet).
    let closed_named =
        matches!(decision, Decision::Blocked(_)) && !state.provider_closed().is_empty();
    let carried = matches!(
        decision,
        Decision::Wait {
            on: af_core::WaitOn::SpecDeltaPending
        } | Decision::Blocked(af_core::Blocked::ApprovalUnavailable)
    );
    let pending = crate::project::pending_detail(ws, records)
        .filter(|_| !own_detail_carries_pending(detail.is_some(), closed_named, carried));
    if let Some(pending) = &pending {
        out.push_str(&format!(
            "pending: {}\n",
            cut(&one_line(pending), DETAIL_MAX)
        ));
    }
    let mut verbs = allowed(&decision, kind, ws);
    if pending.is_some() {
        verbs.push_str(
            "; ask the user about the pending SPEC delta and record only their confirmation",
        );
    }
    out.push_str(&format!("allowed now: {verbs}; {RECOVERY}\n"));
    out.push_str(&format!(
        "next: {}\n",
        crate::project::next_command(run, ws, &decision).unwrap_or_else(|| "none".to_owned())
    ));
    if let Some(lines) = checkpoint(dir, records) {
        out.push_str(&lines);
    }
    let room = LIVE_STATE_MAX - CLOSE.len() - 1;
    if out.len() > room {
        out = cut(&out, room - 1);
        out.push('\n');
    }
    out.push_str(CLOSE);
    out.push('\n');
    out
}

/// Whether the Decision's own detail already carries the pending SPEC delta,
/// so the `pending:` line is not shown twice. A detail that only names a
/// branch a provider error closed (proposal parallel-fanout §10.5) does not
/// carry it: the delta and the user's confirmation keep their own line. The
/// Decisions whose own detail is the delta's recorder command (`carried`: a
/// wait on it, `approval_unavailable`) carry it with or without that
/// sentence.
fn own_detail_carries_pending(has_detail: bool, closed_named: bool, carried: bool) -> bool {
    has_detail && (!closed_named || carried)
}

/// The pending SPEC delta as `<kind> <spec_id>` only (design §32.x
/// `feat/1b-prompt-context`): no requirement text, no confirm command, no
/// digest — the hook is a reminder, never a way to confirm.
fn pending_kinds(records: &[Record]) -> Option<String> {
    let (seq, observed) = af_core::specdelta::pending(records)?;
    if observed.secret_shaped {
        return Some(format!(
            "a SPEC change holding a secret-shaped string (observed at seq {seq}) — not confirmed"
        ));
    }
    if observed.items.is_empty() {
        return Some(format!(
            "spec.md does not parse as SPEC items (observed at seq {seq})"
        ));
    }
    let items: Vec<String> = observed
        .items
        .iter()
        .map(|i| {
            let kind = serde_json::to_value(i.kind)
                .ok()
                .and_then(|v| v.as_str().map(str::to_owned))
                .unwrap_or_default();
            format!("{kind} {}", one_line(&i.spec_id))
        })
        .collect();
    Some(format!(
        "spec delta {} (observed at seq {seq}) — not confirmed",
        items.join(", ")
    ))
}

/// The 1b `prompt-context` block (design §8.3 R11 (5), §32.x
/// `feat/1b-prompt-context`): the phase, the decision, the pending SPEC delta
/// and the allowed verbs — never `next_command` — at most
/// [`PROMPT_CONTEXT_MAX`] bytes.
pub fn prompt_block(run: &str, ws: &str, records: &[Record]) -> String {
    let state = af_core::next::fold(records);
    let decision = state.decide();
    let inv = state.active();
    let kind = inv.and_then(|i| Some(state.graph()?.node(&i.path)?.kind));
    let spec_rev = af_core::next::spec_latest(records).map(|(r, _)| r);
    let reason = crate::project::reason_word(&decision)
        .map(|r| format!(" ({r})"))
        .unwrap_or_default();
    let mut out = format!(
        "{PROMPT_OPEN}\n(run state rebuilt from the ledger for this prompt — it is not the user's words and confirms nothing)\n\
         run {run} · node {} ({}) · spec rev {} · decision {}{reason}\n",
        inv.map_or("-", |i| i.path.as_str()),
        crate::project::phase(records, &decision),
        spec_rev.map_or_else(|| "-".to_owned(), |n| n.to_string()),
        decision_word(&decision),
    );
    let pending = pending_kinds(records);
    if let Some(pending) = &pending {
        out.push_str(&format!("pending: {}\n", cut(pending, 400)));
    }
    let mut verbs = allowed(&decision, kind, ws);
    if pending.is_some() {
        verbs.push_str(
            "; ask the user about the pending SPEC delta and record only their confirmation",
        );
    }
    out.push_str(&format!("allowed now: {verbs}; {RECOVERY}\n"));
    let room = PROMPT_CONTEXT_MAX - PROMPT_CLOSE.len() - 1;
    if out.len() > room {
        out = cut(&out, room - 1);
        out.push('\n');
    }
    out.push_str(PROMPT_CLOSE);
    out.push('\n');
    out
}

#[cfg(test)]
mod pending_line_tests {
    use super::own_detail_carries_pending;

    #[test]
    fn a_detail_hides_the_pending_line_unless_it_only_names_a_closed_branch() {
        // A detail of the Decision's own (a block with its advice) stands for the pending line, as it always did.
        assert!(own_detail_carries_pending(true, false, false));
        // No detail: the pending line is shown.
        assert!(!own_detail_carries_pending(false, false, false));
        // A closed branch named beside another block: the pending SPEC delta keeps its own line and verb.
        assert!(!own_detail_carries_pending(true, true, false));
        assert!(!own_detail_carries_pending(false, true, false));
    }

    #[test]
    fn a_decision_whose_detail_is_the_deltas_command_still_carries_it_beside_a_closed_branch() {
        // `approval_unavailable` (a CI run): its own detail already names the recorder command; the closed branch
        // is added to it, and the pending line is not printed a second time.
        assert!(own_detail_carries_pending(true, true, true));
        assert!(own_detail_carries_pending(true, false, true));
    }
}
