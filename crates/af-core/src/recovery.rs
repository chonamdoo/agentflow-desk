//! INV-9 recovery classes of the `blocked` reasons (design §4.3 INV-9, §6
//! 해소 규칙 표, §32.x PR 15).
//!
//! Every reason is either **resume-closed** (Σ′: `status`, `continue
//! [--approve] [--take-over] [--run] [--clear-stale-lock]` and the user's own
//! git actions bring the same run forward) or a member of the fixed
//! **abort-only** enumeration. `revision_cap` is the one conditional member:
//! resume-closed while acks are left, abort-only after. The classification
//! is display (`status`, `boundary --dump-constants`), never an input of
//! `next()` (INV-1).

use alloc::vec::Vec;
use serde::Serialize;

use crate::decision::{Blocked, Decision};
use crate::ledger::Record;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    ResumeClosed,
    AbortOnly,
}

/// The exit words (§32.x PR 15): Σ′ verbs, an environment action, `abort`.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Exit {
    /// `continue` re-evaluates (re-observes, re-runs).
    Continue,
    /// `continue --approve <token>`.
    Approve,
    /// The user's own git action on the leader or the bound int ws.
    Git,
    /// The recorder `af policy override`.
    Override,
    /// An environment action (free disk, end a stuck process, bring a
    /// backend or provider back) — never a file deletion.
    Env,
    /// `abort`, then a new run.
    Abort,
}

/// The fixed abort-only reasons (sorted).
pub const ABORT_ONLY_REASONS: &[&str] = &[
    "attempt_cap",
    "budget",
    "bundle_invalid",
    "ci_repair_cap",
    "claim_missing",
    "graph_fuel",
    "hook_integrity",
    "ledger_corrupt",
    "plan_revs_exhausted",
    "review_cap",
    "rework_cap",
    "schema_ahead",
    "timeout",
];

/// Conditional members: `(reason, when)`.
pub const ABORT_ONLY_CONDITIONAL: &[(&str, &str)] = &[("revision_cap", "acks_exhausted")];

/// Abort-only states that are not a `blocked` reason (sorted).
pub const ABORT_ONLY_STATES: &[&str] = &["git_missing", "managed_unknown", "runtime_replaced"];

/// The reason name of a `blocked` value (its serde tag).
pub fn reason(blocked: &Blocked) -> &'static str {
    match blocked {
        Blocked::Budget => "budget",
        Blocked::BudgetUnknown => "budget_unknown",
        Blocked::Timeout => "timeout",
        Blocked::UnknownUnresolved => "unknown_unresolved",
        Blocked::SchemaAhead => "schema_ahead",
        Blocked::BundleInvalid => "bundle_invalid",
        Blocked::Io => "io",
        Blocked::LedgerCorrupt => "ledger_corrupt",
        Blocked::DriftUnmeasured => "drift_unmeasured",
        Blocked::ReviewCap => "review_cap",
        Blocked::ReviewUnavailable => "review_unavailable",
        Blocked::PlanRevsExhausted => "plan_revs_exhausted",
        Blocked::GateUnavailable => "gate_unavailable",
        Blocked::LeaderHeadDrift { .. } => "leader_head_drift",
        Blocked::LeaderStatusDrift => "leader_status_drift",
        Blocked::RepoMetadataTampered => "repo_metadata_tampered",
        Blocked::HookIntegrity => "hook_integrity",
        Blocked::ClaimMissing => "claim_missing",
        Blocked::CrossRepoScope => "cross_repo_scope",
        Blocked::AttemptCap => "attempt_cap",
        Blocked::ReworkCap => "rework_cap",
        Blocked::GraphFuel => "graph_fuel",
        Blocked::GraphDeclared { .. } => "graph_declared",
        Blocked::ApprovalUnavailable => "approval_unavailable",
        Blocked::DoneUnmet { .. } => "done_unmet",
        Blocked::VerifyInvalid => "verify_invalid",
        Blocked::RevisionCap => "revision_cap",
        Blocked::RenderOverflow { .. } => "render_overflow",
        Blocked::ProviderUnavailable { .. } => "provider_unavailable",
        Blocked::SchemaErrorCap { .. } => "schema_error_cap",
        Blocked::DecisionCap => "decision_cap",
        Blocked::ExecUnavailable => "exec_unavailable",
        Blocked::CiRepairCap => "ci_repair_cap",
        Blocked::IntMoved => "int_moved",
    }
}

/// The class and the exits of `blocked`; `acks_left` decides
/// `revision_cap` (an ack is still due).
pub fn classify(blocked: &Blocked, acks_left: bool) -> (Class, &'static [Exit]) {
    use Exit::*;
    const ABORT: (Class, &[Exit]) = (Class::AbortOnly, &[Abort]);
    if ABORT_ONLY_REASONS.contains(&reason(blocked)) {
        return ABORT;
    }
    let exits: &'static [Exit] = match blocked {
        Blocked::RevisionCap if !acks_left => return ABORT,
        Blocked::RevisionCap => &[Approve],
        Blocked::Io
        | Blocked::DriftUnmeasured
        | Blocked::ReviewUnavailable
        | Blocked::GateUnavailable
        | Blocked::ExecUnavailable => &[Env, Continue],
        Blocked::LeaderHeadDrift { .. }
        | Blocked::RepoMetadataTampered
        | Blocked::DoneUnmet { .. }
        | Blocked::ApprovalUnavailable
        | Blocked::IntMoved => &[Git, Continue],
        Blocked::LeaderStatusDrift => &[Approve, Git],
        Blocked::RenderOverflow { .. } | Blocked::SchemaErrorCap { .. } | Blocked::DecisionCap => {
            &[Override, Continue]
        }
        Blocked::ProviderUnavailable {
            exhausted: true, ..
        } => &[Override, Continue],
        _ => &[Continue],
    };
    (Class::ResumeClosed, exits)
}

/// The bounded managed CLI never recovers missing stop authority from PID
/// liveness. Safe persisted stop receipts can be collected by `continue`.
pub fn managed_unknown(records: &[Record]) -> bool {
    managed_unknown_unproven(records) || provider_closed(records)
}

/// Whether a fan_out branch's latest generation was closed Unknown by a
/// worker's non-consuming provider error (proposal parallel-fanout §10.5):
/// its stop is proven, but nothing can launch that branch again.
pub fn provider_closed(records: &[Record]) -> bool {
    !crate::next::fold(records).provider_closed().is_empty()
}

/// [`managed_unknown`] without the provider-closed branches: a generation
/// whose stop authority is unproven (or the bounded generation is exhausted).
pub fn managed_unknown_unproven(records: &[Record]) -> bool {
    use crate::record::Payload;
    // A fan-out (proposal parallel-fanout §3.7): a branch generation launched
    // without a quiescent stop receipt of its original supervisor (or
    // cancelled) and neither failed nor published is Unknown, whatever the
    // other branches did. Only the replaced-and-cancelled exemption below
    // looks at the other branches.
    let fans_out = crate::next::fold(records).graph().is_some_and(|g| {
        g.graph
            .nodes
            .iter()
            .any(|n| n.kind == crate::graph::Kind::FanOut)
    });
    if fans_out {
        // A replaced-and-cancelled generation waiting for collection is only
        // exempt while no other unresolved generation holds a quiescent
        // receipt the collector refuses: `continue` can never close that one.
        // The run is abort-only (INV-9) only when no generation is collectible
        // as defined below (closing the exempt one moves nothing): if any
        // task's latest kept generation is collectible,
        // `continue` collects it and `next()` moves on, so the refused branch
        // (it stays `Running`, not blocked) does not hide that exit. Only a
        // task's current generation counts either way: the collector reads
        // each task's latest allocation alone and refuses a replaced one
        // (`check_current_task`), so a stale generation a later allocation or a
        // SPEC revision replaced is never collected and never blocks the run.
        let state = crate::next::fold(records);
        let mut exempt = false;
        let mut refused = false;
        let mut collectible = false;
        for r in records {
            let Payload::ManagedAllocated(a) = &r.payload else {
                continue;
            };
            if r.task.as_deref().is_some_and(|task| {
                crate::next::managed_unstarted_retired(records, task, a.attempt)
            }) {
                continue;
            }
            let mine = |s: &&Record| s.task == r.task && s.attempt == Some(a.attempt);
            let resolved = records.iter().filter(mine).any(|s| {
                matches!(
                    s.payload,
                    Payload::TaskFailed(_) | Payload::TaskPublished(_) | Payload::TaskUnknown(_)
                )
            });
            if resolved {
                continue;
            }
            let quiescent = records
                .iter()
                .filter(mine)
                .any(|s| matches!(&s.payload, Payload::ManagedStopped(x) if x.quiescent));
            if !quiescent {
                return true;
            }
            // The collector picks the task's latest `ManagedAllocated` only.
            let latest = records.iter().rev().find_map(|s| match &s.payload {
                Payload::ManagedAllocated(x) if s.task == r.task => Some(x.attempt),
                _ => None,
            }) == Some(a.attempt);
            let cancelled = records.iter().any(|s| {
                matches!(&s.payload, Payload::AttemptCancelled(c)
                    if Some(c.task.as_str()) == r.task.as_deref() && c.attempt == a.attempt)
            });
            if cancelled {
                // A generation a SPEC revision replaced and the controller
                // cancelled, with its original supervisor's quiescent stop
                // receipt, is waiting for collection (`task.unknown{cancelled}`,
                // proposal parallel-fanout §10.3 decision 2), not unproven; a
                // manual cancel, a cancel with no receipt or a non-quiescent
                // receipt stays unproven.
                if r.task.as_deref().is_some_and(|task| {
                    crate::next::replaced_and_cancelled(records, task, a.attempt)
                }) {
                    // The collector may close it as `task.unknown{cancelled}`, but `next()` reads
                    // `TaskUnknown` only for a provider error, so that close moves nothing and the
                    // generation is never collectible.
                    exempt = true;
                    continue;
                }
                return true;
            }
            if !latest {
                continue;
            }
            // The collector closes the latest generation only while the plan
            // keeps it (`generation_kept == Some(true)`, `check_current_task`;
            // `None` is refused). `None` cannot occur while a generation is
            // exempt, since `replaced_and_cancelled` needs `Some(false)`, which
            // needs the latest plan's spec_rev to equal the latest SPEC rev for
            // the whole ledger; so this is the collector's own test, not a
            // narrower one.
            let kept = r
                .task
                .as_deref()
                .is_some_and(|task| state.generation_kept(task, r.seq) == Some(true));
            if !kept {
                continue;
            }
            let receipts = || {
                records
                    .iter()
                    .filter(mine)
                    .filter_map(|s| match &s.payload {
                        Payload::ManagedStopped(x) if x.quiescent => Some(x),
                        _ => None,
                    })
            };
            refused |= receipts().any(|x| !x.collector_accepts());
            collectible |= receipts().any(|x| x.collector_accepts());
        }
        return exempt && refused && !collectible;
    }
    let allocation = records
        .iter()
        .find(|r| crate::next::is_unretired_managed_allocation(records, r));
    let pending = allocation.is_some()
        && !records
            .iter()
            .any(|r| matches!(r.payload, Payload::ManagedApplied(_)));
    let invalidated = records.iter().any(|r| {
        matches!(
            r.payload,
            Payload::AttemptCancelled(_) | Payload::ProviderError(_) | Payload::TaskFailed(_)
        )
    });
    let stopped = records.iter().any(|r| matches!(&r.payload, Payload::ManagedStopped(s)
        if s.quiescent && s.exit_code == Some(0) && s.signal.is_none() && !s.interrupted && !s.timed_out && !s.escaped && !s.output_truncated && s.spawn_errno.is_none()));
    let exhausted = allocation
        .and_then(|r| match &r.payload {
            Payload::ManagedAllocated(a) => Some(a),
            _ => None,
        })
        .is_some_and(|a| {
            let state = crate::next::fold(records);
            state.active().is_some_and(|inv| {
                inv.id != a.invocation
                    && state
                        .graph()
                        .and_then(|g| g.node(&inv.path).map(|n| n.kind))
                        == Some(crate::graph::Kind::AgentStep)
            })
        });
    pending && (invalidated || !stopped) || exhausted
}

/// The recovery of a run's Decision: `None` when it is not blocked.
pub fn of_decision(records: &[Record], decision: &Decision) -> Option<(Class, Vec<Exit>)> {
    let Decision::Blocked(blocked) = decision else {
        return None;
    };
    // `unknown_unresolved` is abort-only when a generation's stop is unproven
    // or a branch a worker's provider error closed Unknown stops the run
    // there (proposal parallel-fanout §10.5). Any other block keeps its own
    // class and exits: they are shown one at a time, and an approval, an
    // override or a restored head can lead on to a revision that gives the
    // closed branch a new attempt.
    if *blocked == Blocked::UnknownUnresolved && managed_unknown(records) {
        return Some((Class::AbortOnly, alloc::vec![Exit::Abort]));
    }
    let acks_left =
        *blocked == Blocked::RevisionCap && crate::next::fold(records).revision_ack_due().is_some();
    let (class, exits) = classify(blocked, acks_left);
    Some((class, exits.to_vec()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decision::BLOCKED_REASONS;
    use serde_json::json;

    fn blocked(name: &str) -> Blocked {
        let body = match name {
            "leader_head_drift" => json!({"reason": name, "kind": "branch"}),
            "graph_declared" => json!({"reason": name, "node": "n", "key": "k"}),
            "done_unmet" => json!({"reason": name, "missing": []}),
            "render_overflow" => json!({"reason": name, "sections": [], "est_tokens": 1, "max": 0}),
            "provider_unavailable" => json!({"reason": name, "category": "overloaded",
                                              "retry_after": null, "exhausted": false}),
            "schema_error_cap" => json!({"reason": name, "count": 11, "max": 10}),
            _ => json!({"reason": name}),
        };
        Blocked::from_payload(body).unwrap()
    }

    #[test]
    fn every_reason_has_one_class_and_the_enumeration_is_closed() {
        let mut abort = Vec::new();
        for name in BLOCKED_REASONS {
            let b = blocked(name);
            assert_eq!(reason(&b), *name);
            let (class, exits) = classify(&b, true);
            assert!(!exits.is_empty());
            match class {
                Class::AbortOnly => {
                    assert_eq!(exits, &[Exit::Abort]);
                    abort.push(*name);
                }
                Class::ResumeClosed => assert!(!exits.contains(&Exit::Abort)),
            }
        }
        assert_eq!(abort, {
            let mut sorted = ABORT_ONLY_REASONS.to_vec();
            sorted.sort_by_key(|n| BLOCKED_REASONS.iter().position(|r| r == n));
            sorted
        });
        assert!(ABORT_ONLY_REASONS.windows(2).all(|w| w[0] < w[1]));
        assert!(ABORT_ONLY_STATES.windows(2).all(|w| w[0] < w[1]));
        for (name, _) in ABORT_ONLY_CONDITIONAL {
            assert!(BLOCKED_REASONS.contains(name) && !ABORT_ONLY_REASONS.contains(name));
        }
    }

    #[test]
    fn conditional_and_detail_dependent_exits() {
        assert_eq!(
            classify(&Blocked::RevisionCap, false),
            (Class::AbortOnly, &[Exit::Abort][..])
        );
        assert_eq!(
            classify(&Blocked::RevisionCap, true),
            (Class::ResumeClosed, &[Exit::Approve][..])
        );
        let exhausted = Blocked::ProviderUnavailable {
            category: crate::taxonomy::ProviderCategory::Overloaded,
            retry_after: None,
            exhausted: true,
        };
        assert_eq!(
            classify(&exhausted, true).1,
            &[Exit::Override, Exit::Continue]
        );
        assert_eq!(
            classify(&blocked("provider_unavailable"), true).1,
            &[Exit::Continue]
        );
    }
}
