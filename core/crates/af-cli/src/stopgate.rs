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
    let pending = crate::project::finish_pending(records, &decision);
    if (!pending && matches!(decision, Decision::Done))
        || matches!(
            decision,
            Decision::Wait {
                on: WaitOn::RunAborted
            }
        )
    {
        return (Verdict::Allow, ReasonCode::StopGateAllowed);
    }
    let decision = crate::project::shown(records, &decision);
    let status = format!("af status --worktree {ws}");
    let resume = format!("af continue --worktree {ws}");
    if let Some(pending_detail) = crate::project::pending_detail(ws, records) {
        return (
            Verdict::StopNote(format!(
                "agent-flow: run {run} waits for the user (spec_delta_pending) — {pending_detail}"
            )),
            ReasonCode::StopGateSpecPending,
        );
    }
    if let Some(why) = due(records, &decision, ws_path) {
        if let Ok(common_dir) = af_git::common_dir(ws_path)
            && let Some(note) = crate::verify::running_note(
                Some(&common_dir),
                records,
                run,
                &decision,
                Some(&resume),
            )
            .or_else(|| {
                crate::review::running_note(
                    Some(&common_dir),
                    records,
                    run,
                    &decision,
                    Some(&resume),
                    None,
                )
            })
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Map, Value, json};

    fn append_rec(
        raw: &mut Vec<u8>,
        prev: &mut String,
        run: &str,
        seq: u64,
        kind: &str,
        payload: Value,
    ) {
        let mut obj = Map::new();
        obj.insert("actor".into(), json!({"kind": "controller"}));
        obj.insert("payload".into(), payload);
        obj.insert("prev_hash".into(), json!(prev.as_str()));
        obj.insert("run".into(), json!(run));
        obj.insert("schema".into(), json!(1));
        obj.insert("seq".into(), json!(seq));
        obj.insert("ts".into(), json!("2026-11-24T00:00:00Z"));
        obj.insert("type".into(), json!(kind));
        let hash =
            af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(obj.clone())));
        obj.insert("hash".into(), json!(hash));
        raw.extend(af_core::ledger::canonical(&Value::Object(obj)));
        raw.push(b'\n');
        *prev = hash;
    }

    #[test]
    fn finish_pending_blocks_stop_until_run_done_is_recorded() {
        let run = "0192f3a4-5b6c-7000-8000-0000000000b1";
        let ws = format!("int-{run}");
        let mut raw = Vec::new();
        let mut prev = af_core::GENESIS.to_owned();
        append_rec(
            &mut raw,
            &mut prev,
            run,
            1,
            "run.created",
            json!({
                "kit_version": "2.0.0-alpha.2",
                "render_format": "1",
                "pricing_digest": "p",
                "prompt_protocol_digest": "pp",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0000000000000000000000000000000000000001",
                "cost": {"coverage": "none"},
            }),
        );
        let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
        append_rec(
            &mut raw,
            &mut prev,
            run,
            2,
            "policy.pinned",
            json!({
                "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                "max_node_invocations": null,
                "provider_retry": {"max": 3, "backoff_s": [1]},
                "verify": {"rerun_on_fail": 1}, "changed_paths_max": 10,
            }),
        );
        append_rec(
            &mut raw,
            &mut prev,
            run,
            3,
            "bundle.pinned",
            json!({
                "graph": {
                    "id": "core-stage1", "version": 1, "digest_source": "d",
                    "digest_expanded": digest, "treatment_digest": "d", "subgraphs": {},
                    "node_types": {}, "prompts": {}, "loader_format": "1",
                    "source": null, "eval_status": "candidate", "selected_by": "explicit",
                },
                "team": null, "skills": {}, "skills_placements": {},
                "profile": {
                    "stacks": [], "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d", "stacks_declaration_digest": "d",
                    "effective_digest": "d",
                },
            }),
        );
        let base = "0000000000000000000000000000000000000001";
        let head = "0000000000000000000000000000000000000002";
        append_rec(
            &mut raw,
            &mut prev,
            run,
            4,
            "spec.baselined",
            json!({
                "rev": 1,
                "cause": "initial",
                "artifact_path": ".agent-flow/spec.md",
                "artifact_digest": "d".repeat(64),
                "items": [],
            }),
        );
        append_rec(
            &mut raw,
            &mut prev,
            run,
            5,
            "plan.validated",
            json!({
                "rev": 1,
                "cause": "initial",
                "spec_rev": 1,
                "tasks": [],
            }),
        );
        append_rec(
            &mut raw,
            &mut prev,
            run,
            6,
            "evidence.tree",
            json!({
                "sha": head,
                "clean": true,
                "diff": {"base_oid": base, "target_oid": head},
                "changed_paths": ["flag.txt"],
                "changed_paths_digest": "d".repeat(64),
                "changed_paths_truncated": false,
                "tree_hash": head,
            }),
        );
        append_rec(
            &mut raw,
            &mut prev,
            run,
            7,
            "evidence.integrity",
            json!({
                "sha": head,
                "tree_hash": head,
                "ok": true,
                "flags": {},
            }),
        );
        for (seq, reviewer) in [(8, "codex"), (9, "claude")] {
            append_rec(
                &mut raw,
                &mut prev,
                run,
                seq,
                "evidence.review",
                json!({
                    "sha": head,
                    "tree_hash": head,
                    "verdict": "approve",
                    "reviewer": reviewer,
                    "provenance": {
                        "provider_path": "/bin/true",
                        "provider_version": "1",
                        "provider_digest": "d",
                        "template_digest": "t",
                        "render_format": "1",
                    },
                }),
            );
        }
        append_rec(
            &mut raw,
            &mut prev,
            run,
            10,
            "node.entered",
            json!({
                "invocation": "inv-1",
                "path": "done",
                "kind": "done",
                "scope": "run",
                "cause": "start",
                "inputs": {},
            }),
        );
        let read_pending = af_core::read(&raw, run);
        assert_eq!(read_pending.error, None);
        let pending_recs = &read_pending.ledger.records;
        assert_eq!(af_core::next::fold(pending_recs).decide(), Decision::Done);
        assert!(crate::project::finish_pending(
            pending_recs,
            &Decision::Done
        ));
        let (verdict, reason) = judge_with_reason(
            run,
            &ws,
            Path::new("/nonexistent"),
            pending_recs,
            Some(false),
            false,
        );
        assert!(matches!(verdict, Verdict::StopBlock(_)), "{verdict:?}");
        assert_eq!(reason, crate::diag::ReasonCode::StopGateDueBlocked);

        append_rec(
            &mut raw,
            &mut prev,
            run,
            11,
            "run.done",
            json!({"sha": head}),
        );
        let read_done = af_core::read(&raw, run);
        assert_eq!(read_done.error, None);
        let done_recs = &read_done.ledger.records;
        assert!(!crate::project::finish_pending(done_recs, &Decision::Done));
        let (verdict_done, reason_done) = judge_with_reason(
            run,
            &ws,
            Path::new("/nonexistent"),
            done_recs,
            Some(false),
            false,
        );
        assert_eq!(verdict_done, Verdict::Allow);
        assert_eq!(reason_done, crate::diag::ReasonCode::StopGateAllowed);
    }
}
