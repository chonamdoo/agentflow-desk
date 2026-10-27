//! The policy input of `next()` (design §4.3 INV-1: "policy, including the
//! pinned expanded graph"). It is pinned in the ledger (`policy.pinned`,
//! `bundle.pinned`) and read from there; kit defaults (§10.3, G-P1, R15)
//! apply only to keys a pin leaves out.

use alloc::vec;
use alloc::vec::Vec;
use serde::{Deserialize, Serialize};

use crate::ledger::Ledger;
use crate::record::{Payload, StackPin, VerifyStacks};

/// `policy.pinned` payload. Unknown keys are rejected; missing keys take the
/// kit default.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    pub max_attempts: u32,
    pub max_plan_revs: u32,
    pub review_rounds_max: u32,
    pub max_plan_submissions: u32,
    pub max_revisions: u32,
    pub max_revision_acks: u32,
    pub max_node_invocations: Option<u32>,
    pub provider_retry: ProviderRetry,
    pub verify: VerifyLimits,
    pub changed_paths_max: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_attempts: 3,
            max_plan_revs: 2,
            review_rounds_max: 3,
            max_plan_submissions: 5,
            max_revisions: 3,
            max_revision_acks: 2,
            max_node_invocations: None,
            provider_retry: ProviderRetry::default(),
            verify: VerifyLimits::default(),
            changed_paths_max: 4096,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct ProviderRetry {
    pub max: u32,
    pub backoff_s: Vec<u64>,
}

impl Default for ProviderRetry {
    fn default() -> Self {
        Self {
            max: 3,
            backoff_s: vec![30, 120, 600],
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields, default)]
pub struct VerifyLimits {
    pub rerun_on_fail: u32,
}

impl Default for VerifyLimits {
    fn default() -> Self {
        Self { rerun_on_fail: 1 }
    }
}

/// Everything `next()` reads besides the ledger's state records.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Policy {
    pub limits: Limits,
    pub stacks: Vec<StackPin>,
    pub verify_stacks: VerifyStacks,
}

impl Policy {
    /// The policy pinned in `ledger` (the first `policy.pinned` and
    /// `bundle.pinned` records; a run pins once at `start`).
    pub fn pinned_in(ledger: &Ledger) -> Policy {
        let mut policy = Policy::default();
        let mut have_limits = false;
        let mut have_bundle = false;
        for record in &ledger.records {
            match &record.payload {
                Payload::PolicyPinned(limits) if !have_limits => {
                    policy.limits = limits.clone();
                    have_limits = true;
                }
                Payload::BundlePinned(bundle) if !have_bundle => {
                    policy.stacks = bundle.profile.stacks.clone();
                    policy.verify_stacks = bundle.profile.policy.verify.stacks;
                    have_bundle = true;
                }
                _ => {}
            }
        }
        policy
    }
}
