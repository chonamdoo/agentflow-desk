//! `Decision` (design §6: fixed enum) and the `blocked` reasons (§6, §12).

use alloc::string::String;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::taxonomy::{HeadDriftKind, ProviderCategory};

/// The fixed Decision enum: `spawn|verify|probe|review|merge|render|pause|
/// advance|wait|done|blocked`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "decision", rename_all = "snake_case")]
pub enum Decision {
    Spawn,
    Verify {
        sha: String,
        stacks: Vec<String>,
    },
    Probe,
    Review,
    Merge,
    Render,
    Pause,
    /// `emit(key)` of the active node: `continue` takes the edge `node.key
    /// → to` (one `edge.taken`).
    Advance {
        node: String,
        key: String,
        to: String,
    },
    Wait {
        on: WaitOn,
    },
    Done,
    Blocked(Blocked),
}

/// Why `wait` (no forward key and not blocked).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum WaitOn {
    /// A spec delta was observed and is not confirmed (R11 §5.2): the
    /// run-scope forward edges wait for `spec confirm` or a restored artifact.
    SpecDeltaPending,
    /// §35 5: a blocking decision the worker declared is unanswered — the
    /// run-scope forward edges wait for `af decision answer` (or abort).
    UserDecisionPending,
    /// §35 4: the work node's clean tree has no handoff bound to it that
    /// states its open decisions (an empty array is an explicit "none").
    HandoffPending,
    /// An index-mode skill marked `required_read` (or `lock: true`) has not
    /// been read in full (`skill.read{coverage: "full"}`) for this invocation.
    SkillReadPending,
    /// The run ended with `run.aborted`; nothing further is decided.
    RunAborted,
    /// No handler of this stage computes a step for the current state
    /// (the graph interpreter arrives with feat/1-cost-graph).
    NoHandler,
}

/// The `blocked` reasons — a closed enum (§6). `run.blocked` payloads are
/// exactly this shape.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "reason", rename_all = "snake_case", deny_unknown_fields)]
pub enum Blocked {
    Budget,
    BudgetUnknown,
    Timeout,
    UnknownUnresolved,
    SchemaAhead,
    BundleInvalid,
    Io,
    LedgerCorrupt,
    DriftUnmeasured,
    ReviewCap,
    ReviewUnavailable,
    PlanRevsExhausted,
    GateUnavailable,
    LeaderHeadDrift {
        kind: HeadDriftKind,
    },
    LeaderStatusDrift,
    RepoMetadataTampered,
    HookIntegrity,
    ClaimMissing,
    CrossRepoScope,
    AttemptCap,
    ReworkCap,
    GraphFuel,
    GraphDeclared {
        node: String,
        key: String,
    },
    ApprovalUnavailable,
    DoneUnmet {
        missing: Vec<String>,
    },
    VerifyInvalid,
    RevisionCap,
    RenderOverflow {
        sections: Vec<String>,
        est_tokens: u64,
        max: u64,
    },
    ProviderUnavailable {
        category: ProviderCategory,
        retry_after: Option<u64>,
        exhausted: bool,
    },
    SchemaErrorCap {
        count: u64,
        max: u64,
    },
    /// §35 5: the run opened more blocking decisions than
    /// `policy.decisions.max_total` (an override or abort resolves it).
    DecisionCap,
    ExecUnavailable,
    CiRepairCap,
    /// Proposal parallel-fanout §3.7: during fan_out or integrate the
    /// integration workspace is not at the HEAD the controller recorded
    /// (re-evaluated: the user's own git action brings it back).
    IntMoved,
}

/// Every `wait.on` name, in declaration order (§6, §35: the recovery
/// matrix covers the wait states too).
pub const WAIT_ON: &[&str] = &[
    "spec_delta_pending",
    "user_decision_pending",
    "handoff_pending",
    "run_aborted",
    "no_handler",
];

/// Every `blocked` reason name, in declaration order.
pub const BLOCKED_REASONS: &[&str] = &[
    "budget",
    "budget_unknown",
    "timeout",
    "unknown_unresolved",
    "schema_ahead",
    "bundle_invalid",
    "io",
    "ledger_corrupt",
    "drift_unmeasured",
    "review_cap",
    "review_unavailable",
    "plan_revs_exhausted",
    "gate_unavailable",
    "leader_head_drift",
    "leader_status_drift",
    "repo_metadata_tampered",
    "hook_integrity",
    "claim_missing",
    "cross_repo_scope",
    "attempt_cap",
    "rework_cap",
    "graph_fuel",
    "graph_declared",
    "approval_unavailable",
    "done_unmet",
    "verify_invalid",
    "revision_cap",
    "render_overflow",
    "provider_unavailable",
    "schema_error_cap",
    "decision_cap",
    "exec_unavailable",
    "ci_repair_cap",
    "int_moved",
];

impl Decision {
    pub fn is_blocked(&self) -> bool {
        matches!(self, Decision::Blocked(_))
    }
}

impl Blocked {
    /// Parse a `run.blocked` payload. serde ignores extra keys next to the
    /// tag of a unit variant, so the payload must also re-serialise to
    /// exactly itself (no extra, no missing key).
    pub fn from_payload(payload: serde_json::Value) -> Result<Blocked, String> {
        let blocked: Blocked =
            serde_json::from_value(payload.clone()).map_err(|e| alloc::format!("{e}"))?;
        let again = serde_json::to_value(&blocked).map_err(|e| alloc::format!("{e}"))?;
        if again != payload {
            return Err(String::from(
                "run.blocked payload has keys outside its reason",
            ));
        }
        Ok(blocked)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn blocked_serialises_flat_under_decision() {
        let d = Decision::Blocked(Blocked::ProviderUnavailable {
            category: ProviderCategory::Overloaded,
            retry_after: Some(30),
            exhausted: false,
        });
        assert_eq!(
            serde_json::to_value(&d).unwrap(),
            json!({"decision": "blocked", "reason": "provider_unavailable",
                   "category": "overloaded", "retry_after": 30, "exhausted": false})
        );
        assert_eq!(
            serde_json::to_value(Decision::Blocked(Blocked::AttemptCap)).unwrap(),
            json!({"decision": "blocked", "reason": "attempt_cap"})
        );
    }

    #[test]
    fn every_listed_reason_round_trips_and_unknown_ones_fail() {
        for name in BLOCKED_REASONS {
            let body = match *name {
                "leader_head_drift" => json!({"reason": name, "kind": "branch"}),
                "graph_declared" => json!({"reason": name, "node": "n", "key": "k"}),
                "done_unmet" => json!({"reason": name, "missing": []}),
                "render_overflow" => {
                    json!({"reason": name, "sections": [], "est_tokens": 1, "max": 0})
                }
                "provider_unavailable" => json!({"reason": name, "category": "auth",
                                                  "retry_after": null, "exhausted": true}),
                "schema_error_cap" => json!({"reason": name, "count": 11, "max": 10}),
                _ => json!({"reason": name}),
            };
            let parsed = Blocked::from_payload(body.clone()).unwrap();
            assert_eq!(serde_json::to_value(&parsed).unwrap(), body);
        }
        assert!(Blocked::from_payload(json!({"reason": "verify_fail"})).is_err());
        assert!(Blocked::from_payload(json!({"reason": "attempt_cap", "x": 1})).is_err());
        assert!(
            Blocked::from_payload(json!({"reason": "provider_unavailable", "category": "auth",
                                         "exhausted": true}))
            .is_err()
        );
    }
}
