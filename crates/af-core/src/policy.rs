//! The policy input of `next()` (design §4.3 INV-1: "policy, including the
//! pinned expanded graph"). It is exactly what the ledger pins —
//! `policy.pinned` and `bundle.pinned`, once each — and nothing is filled in
//! from kit constants: a missing or repeated pin is `blocked(bundle_invalid)`
//! (see `next`) and a missing key is corruption.

use alloc::vec::Vec;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::record::{StackPin, VerifyStacks};

/// `policy.pinned` payload (§5). The ten keys this stage reads are required
/// (`max_node_invocations` is `x|null`: the key is required, null allowed).
/// The keys feat/1-profile-yaml records and later PRs apply are accepted
/// so their ledgers stay readable here; this stage never reads them, so no
/// value is supplied for them.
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

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelPolicy {
    pub fallback: Value,
}

/// Everything `next()` reads besides the ledger's state records.
#[derive(Clone, Debug, PartialEq)]
pub struct Policy {
    pub limits: Limits,
    pub stacks: Vec<StackPin>,
    pub verify_stacks: VerifyStacks,
}
