//! The one failure taxonomy (design §12, product-gaps G-P3): `task.failed`
//! causes, `worker.exited` causes, `provider.error` categories, `plan.rejected`
//! reasons and the `blocked` reasons (in `decision`). All closed enums.

use serde::{Deserialize, Serialize};

/// `worker.exited.cause` (G-P3).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum WorkerExitCause {
    Completed,
    MaxTurns,
    Budget,
    Signal,
    ProviderError,
    ContextLimit,
    StructuredOutputMissing,
    Cancelled,
    Unknown,
}

/// `task.failed.cause`: the attempt-consuming outcomes (§4.2 retry causes,
/// G-P1 consuming provider categories, G-P3 consuming exit causes, §9
/// `history_not_linear`).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum FailedCause {
    /// Proposal parallel-fanout §3.2: a branch candidate changed a path
    /// outside its task's write_scope (or a gitlink): never published.
    WriteScope,
    MaxTurns,
    Budget,
    ContextLimit,
    MaxOutputTokens,
    InvalidOutput,
    StructuredOutputMissing,
    HistoryNotLinear,
    Timeout,
    Crash,
    Signal,
    Unknown,
}

/// `provider.error.kind`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ProviderKind {
    Worker,
    Reviewer,
    Planner,
}

/// `provider.error.category` (G-P1).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCategory {
    RateLimit,
    SpendCap,
    Overloaded,
    ServerError,
    Timeout,
    ModelNotFound,
    Auth,
    ContextLimit,
    MaxOutputTokens,
    ResponseIncomplete,
    InvalidOutput,
    Unknown,
}

impl ProviderCategory {
    /// Categories that consume the attempt (`task.failed{cause}`); every
    /// other category is `blocked(provider_unavailable)` and consumes
    /// nothing (G-P1).
    pub fn consumes_attempt(self) -> bool {
        matches!(
            self,
            Self::ContextLimit | Self::MaxOutputTokens | Self::InvalidOutput
        )
    }
}

/// `plan.rejected.reason` (G-P5).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum PlanRejectedReason {
    /// Proposal parallel-fanout §3.1 P2–P4 (a graph with a `fan_out` only).
    WriteScopeOverlap,
    /// Proposal orchestrate-mode §0 rule S (2): a task's `write_scope`
    /// overlaps the plan's `frozen` set (`orchestrate@1` only).
    WriteScopeFrozen,
    WriteScopeWildcard,
    DependsOnUnsupported,
    SchemaInvalid,
    UnassignedCriteria,
    BadDependsOn,
    WriteScope,
    MaxTasks,
    StaleSpecRev,
    NoChange,
    RenderBudget,
    SecretShaped,
}

/// `blocked(leader_head_drift{kind})` (§7.2).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum HeadDriftKind {
    Branch,
    NonFf,
    Unrecorded,
    RunCommits,
}
