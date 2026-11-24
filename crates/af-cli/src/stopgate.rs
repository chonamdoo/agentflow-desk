//! 1b `stop-gate` (design §32.x `feat/1b-hooks-3`, catalog C11, ledger #228).
//!
//! The owner session's Stop is held once — the reason goes to the model —
//! only when `af continue` would advance the run without anyone answering
//! anything: a controller step is due, or the work node has a commit the
//! run has not been told about. Every other state lets the session end with
//! one line for the user: a wait on the user or on the work node's handoff
//! (§35) is never answered or forced, a blocked run says why. One block per
//! stop chain (`stop_hook_active`); a payload without that field is never
//! blocked. Reads only the ledger, the binding, the int ws `HEAD` file and
//! the ws render spool (whether the render reached the session, §33.7):
//! no process, no write, so the host's timeout is never at stake.

use std::path::Path;

use af_core::graph::Kind;
use af_core::ledger::Record;
use af_core::record::Payload;
use af_core::{Decision, WaitOn};
use af_host::decision::Verdict;

/// Why `af continue` would advance the run now (`None`: it would not).
fn due(records: &[Record], decision: &Decision, ws_path: &Path) -> Option<String> {
    let step = match decision {
        Decision::Spawn => "attempt",
        Decision::Verify { .. } => "verify",
        Decision::Probe => "probe",
        Decision::Review => "review",
        Decision::Merge => "merge",
        Decision::Advance { .. } => "advance",
        Decision::Render => return unreported_commit(records, ws_path),
        _ => return None,
    };
    Some(format!("the controller has a pending {step} step"))
}

/// The work node's int ws `HEAD` differs from the tree the run recorded
/// last (else from the integration base): a commit the run has not seen.
fn unreported_commit(records: &[Record], ws_path: &Path) -> Option<String> {
    let state = af_core::next::fold(records);
    let inv = state.active()?;
    if state.graph()?.node(&inv.path)?.kind != Kind::AgentStep {
        return None;
    }
    let git_dir = af_boundary::repo::git_dir(ws_path)?;
    let common = af_boundary::repo::common_of(&git_dir);
    let head = af_boundary::repo::head(&git_dir, &common)?.oid?;
    let recorded = records
        .iter()
        .rev()
        .find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some(t.sha.clone()),
            _ => None,
        })
        .or_else(|| {
            records.iter().find_map(|r| match &r.payload {
                Payload::RunCreated(c) => Some(c.integration_base_oid.clone()),
                _ => None,
            })
        })?;
    (head != recorded).then(|| {
        format!(
            "the work node's commit {} has not been reported to the run",
            &head[..head.len().min(12)]
        )
    })
}

fn node_path(records: &[Record]) -> String {
    af_core::next::fold(records)
        .active()
        .map_or_else(|| "-".to_owned(), |i| i.path.clone())
}

fn node_kind(records: &[Record]) -> Option<Kind> {
    let state = af_core::next::fold(records);
    let inv = state.active()?;
    Some(state.graph()?.node(&inv.path)?.kind)
}

/// The stop-gate verdict for the live owner session of the run's latest
/// attempt. `active` is the payload's `stop_hook_active` (`None`: absent);
/// `unhanded`: the run renders and that render has not reached the session.
pub(crate) fn judge_with_reason(
    run: &str,
    ws: &str,
    ws_path: &Path,
    records: &[Record],
    active: Option<bool>,
    unhanded: bool,
) -> (Verdict, crate::diag::ReasonCode) {
    use crate::diag::ReasonCode;
    let decision = af_core::next::fold(records).decide();
    if matches!(
        decision,
        Decision::Done
            | Decision::Wait {
                on: WaitOn::RunAborted
            }
    ) {
        return (Verdict::Allow, ReasonCode::StopGateAllowed);
    }
    let status = format!("af status --worktree {ws}");
    let resume = format!("af continue --worktree {ws}");
    // R11: a SPEC delta waits for the user — nothing a block could advance
    // (the run's forward edges are held until they confirm it).
    if let Some(pending) = crate::project::pending_detail(ws, records) {
        return (
            Verdict::StopNote(format!(
                "agent-flow: run {run} waits for the user (spec_delta_pending) — {pending}"
            )),
            ReasonCode::StopGateSpecPending,
        );
    }
    if let Some(why) = due(records, &decision, ws_path) {
        // §33.14: a verify of another process is running — not a step this
        // session should take; it waits and calls `continue` again.
        if let Ok(common_dir) = af_git::common_dir(ws_path)
            && let Some(note) = crate::verify::running_note(
                Some(&common_dir),
                records,
                run,
                &decision,
                Some(&resume),
            )
        {
            let head = format!("agent-flow stop-gate: run {run} is not finished — {note}");
            let v = if active == Some(false) {
                Verdict::StopBlock(format!("{head}; this hook blocks once per stop."))
            } else {
                Verdict::StopNote(format!("{head}."))
            };
            return (v, ReasonCode::StopGateDueRunningNote);
        }
        if active == Some(false) {
            return (
                Verdict::StopBlock(format!(
                    "agent-flow stop-gate: run {run} is not finished — {why}. Before you end, run `{resume}` as a \
                     single direct command (it takes that step and reports where the run stands); this hook blocks \
                     once per stop."
                )),
                ReasonCode::StopGateDueBlocked,
            );
        }
        return (
            Verdict::StopNote(format!(
                "agent-flow stop-gate: not blocking again (one block per stop) — run {run} is not finished: {why}; \
                 run `{resume}`."
            )),
            ReasonCode::StopGateDueBlocked,
        );
    }
    // 2026-11-12 (§33.7, Stage 3b: 21 of 23 sessions that never received
    // their rework render ended on a stop line that said neither where the
    // findings are nor what hands them over): name the render and the call.
    if decision == Decision::Render && unhanded {
        let path = node_path(records);
        if active == Some(false) {
            return (
                Verdict::StopBlock(format!(
                    "agent-flow stop-gate: run {run} waits for this session's step at node {path}, and the render of \
                     that step has not reached this session yet (it says what to do; after a review it carries the \
                     reviewers' findings under 'Rework reasons'). Run `{resume}` — in any form: the agent-flow hook \
                     adds the render and its attempt token after that command — then do the step before you end; \
                     this hook blocks once per stop."
                )),
                ReasonCode::StopGateRenderUnhandedBlocked,
            );
        }
        return (
            Verdict::StopNote(format!(
                "agent-flow stop-gate: not blocking again (one block per stop) — run {run} waits for this session's \
                 step at node {path} and its render has not reached this session yet: run `{resume}` (the hook adds \
                 the render after it); ending the session now leaves the run there (`{status}`)."
            )),
            ReasonCode::StopGateRenderUnhandedBlocked,
        );
    }
    // 2026-11-08 (#12 O-12, Stage 3 pilot: 4 of 6 on runs ended on a note at
    // a render of their own step): a render of this session's plan or work
    // blocks once too, naming the step; the next stop in the chain notes.
    if decision == Decision::Render {
        let step = if node_kind(records) == Some(Kind::Plan) {
            format!(
                "its plan at node {} — `af plan submit <file>` then `{resume}`",
                node_path(records)
            )
        } else {
            format!(
                "its work at node {} (nothing new committed) — commit it, write the handoff and run `{resume}`",
                node_path(records)
            )
        };
        if active == Some(false) {
            return (
                Verdict::StopBlock(format!(
                    "agent-flow stop-gate: run {run} waits for this session's step: {step}. Do that step before \
                     you end; this hook blocks once per stop."
                )),
                ReasonCode::StopGateRenderBlocked,
            );
        }
        return (
            Verdict::StopNote(format!(
                "agent-flow stop-gate: not blocking again (one block per stop) — run {run} waits for this \
                 session's step: {step}; ending the session now leaves the run there (`{status}`)."
            )),
            ReasonCode::StopGateRenderBlocked,
        );
    }
    let detail = crate::project::detail(run, ws, records, &decision);
    let reason = crate::project::reason_word(&decision);
    let message = match &decision {
        Decision::Wait {
            on: WaitOn::SpecDeltaPending | WaitOn::UserDecisionPending,
        } => format!(
            "agent-flow: run {run} waits for the user ({}) — {}",
            reason.as_deref().unwrap_or("-"),
            detail.unwrap_or_else(|| format!("`{status}`"))
        ),
        Decision::Wait {
            on: WaitOn::HandoffPending,
        } => format!(
            "agent-flow: run {run} waits for the work node's handoff (handoff_pending) — {}",
            detail.unwrap_or_else(|| format!("`{status}`"))
        ),
        Decision::Wait {
            on: WaitOn::SkillReadPending,
        } => format!(
            "agent-flow: run {run} waits for required index-mode skill reads (skill_read_pending) — {}",
            detail.unwrap_or_else(|| format!("`{status}`"))
        ),
        Decision::Blocked(_) => format!(
            "agent-flow: run {run} is blocked ({}) — {}",
            reason.as_deref().unwrap_or("-"),
            detail.unwrap_or_else(|| format!("`{status}` names the reason and its recovery"))
        ),
        Decision::Pause => format!("agent-flow: run {run} is paused — `{status}`"),
        _ => format!("agent-flow: run {run} has no step to take here — `{status}`"),
    };
    (
        Verdict::StopNote(message),
        ReasonCode::StopGateFallbackNoted,
    )
}
