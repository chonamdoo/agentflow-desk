//! The policy input of `next()` (design §4.3 INV-1: "policy, including the
//! pinned expanded graph"). It is exactly what the ledger pins —
//! `policy.pinned` and `bundle.pinned`, once each — and nothing is filled in
//! from kit constants: a missing or repeated pin is `blocked(bundle_invalid)`
//! (see `next`) and a missing key is corruption.

use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::record::{StackPin, VerifyStacks};

/// `policy.pinned` payload (§5). The ten keys this stage reads are required
/// (`max_node_invocations` is `x|null`: the key is required, null allowed).
/// The remaining keys (feat/1-profile-yaml declares all of them; later PRs
/// apply them) are optional: a pin without one has that policy off for the
/// run, and `next()` never fills it from a kit constant. Every key's shape is
/// closed (`model.fallback` is the enum `forbid`).
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    pub max_attempts: u32,
    pub max_plan_revs: u32,
    pub review_rounds_max: u32,
    pub max_plan_submissions: u32,
    pub max_revisions: u32,
    pub max_revision_acks: u32,
    #[serde(deserialize_with = "Option::deserialize")]
    pub max_node_invocations: Option<u32>,
    pub provider_retry: ProviderRetry,
    pub verify: VerifyLimits,
    pub changed_paths_max: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_schema_errors: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attempt: Option<AttemptLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render: Option<RenderLimits>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_run_days: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stale_lock_min_age_s: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelPolicy>,
    /// §35 2: open decisions and the exit attestation. Absent: the whole
    /// §35 decision channel is off for the run (1a runs replay unchanged).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decisions: Option<DecisionLimits>,
    /// G-P21 (§32.x feat/1b-observability 4): what the render says about
    /// subagents. Absent (a 1a pin) reads as `read_only` — the same bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subagents: Option<Subagents>,
    /// §7.4 (R13 D-M6, §32.x feat/1b-multi 3): whether the `done` transition
    /// fast-forwards the leader branch. Absent (an older pin) = `never`.
    /// `next()` never reads it: it acts only on the done transition's side.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub leader_ff: Option<LeaderFf>,
    /// §16.3 opt-in controller admission; absent preserves host workflows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_budget: Option<ControllerBudget>,
    /// Proposal parallel-fanout §3.5: concurrent managed branches of a graph
    /// with a `fan_out` (pinned by `start` for such a graph only; absent = 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_parallel: Option<u32>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ControllerBudget {
    pub run_usd: f64,
    pub call_usd: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job_ceiling_usd: Option<f64>,
}

/// `policy.leader_ff` (§7.4; kit default `never`, §21).
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum LeaderFf {
    #[default]
    Never,
    OnDone,
}

/// `policy.subagents` (G-P21, §31: kit default `read_only`). Stage 1 has no
/// means to enforce it in a host session: it is advisory there.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum Subagents {
    On,
    #[default]
    ReadOnly,
    Off,
}

impl Subagents {
    pub fn name(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::ReadOnly => "read_only",
            Self::Off => "off",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct DecisionLimits {
    /// Blocking decisions open at once (a handoff that opens more is invalid).
    pub max_open: u32,
    /// Blocking decisions a run may open in all (`decision_cap` past it).
    pub max_total: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ProviderRetry {
    pub max: u32,
    pub backoff_s: Vec<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct VerifyLimits {
    pub rerun_on_fail: u32,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct AttemptLimits {
    pub max_turns: u64,
    #[serde(deserialize_with = "Option::deserialize")]
    pub budget_usd: Option<f64>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct RenderLimits {
    pub max_tokens: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ModelPolicy {
    pub fallback: PolicyFallback,
}

/// `policy.model.fallback` (§16.2 G-P2, §31): `forbid` is the only stage-1
/// value; anything else is corruption, not a default.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum PolicyFallback {
    Forbid,
}

/// Everything `next()` reads besides the ledger's state records.
#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    pub limits: Limits,
    pub stacks: Vec<StackPin>,
    pub verify_stacks: VerifyStacks,
}
