//! `next(ledger) -> Decision` (design §6; INV-1·INV-2).
//!
//! A pure fold of the validated records followed by a fixed-priority
//! decision. The policy is the ledger's own pins (`policy.pinned`,
//! `bundle.pinned`, once each), so `next()` reads ledger bytes and nothing
//! else; a missing or repeated pin is `blocked(bundle_invalid)`, never kit
//! defaults. This stage carries the skeleton the INV properties need — the
//! graph interpreter (§10: handler dispatch, collectors, fuel, `@blocked`)
//! arrives with feat/1-cost-graph and replaces the `wait(no_handler)` arm.
//!
//! `ts`, `actor` (host, session, user) and every observation label are
//! never read. Observations of a superseded attempt (`attempt` below the
//! task's latest reserved attempt) are fenced out (§4.2, INV-4), and a
//! receipt whose `tree_hash` is not its `sha` is never adopted (INV-5).

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use crate::decision::{Blocked, Decision, WaitOn};
use crate::ledger::{Read, ReadError, Record, read};
use crate::policy::{Limits, Policy};
use crate::record::{AttemptCause, BundlePinned, CostKind, CostStatus, Payload, Seq, VerifyResult};
use crate::stacks::affected;
use crate::taxonomy::{ProviderCategory, ProviderKind, WorkerExitCause};

/// `(invocation, provider kind, task)` — one provider-retry slot (G-P1,
/// v2.10 §32.2 (6)).
type SlotKey = (Option<String>, ProviderKind, Option<String>);

#[derive(Clone, Debug, Default)]
struct Slot {
    /// Non-consuming errors since the last successful observation: the
    /// count of the current recovery generation.
    errors: u32,
    last_seq: Seq,
    last_attempt: Option<u64>,
    category: Option<ProviderCategory>,
    retry_after_s: Option<u64>,
    error_calls: BTreeSet<String>,
}

#[derive(Clone, Debug, Default)]
struct TaskAttempts {
    invocation: Option<String>,
    retries: u32,
    latest_attempt: u64,
    failed: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Terminal {
    Done,
    Aborted,
}

/// The fold state of a ledger prefix.
#[derive(Clone, Debug, Default)]
pub struct State {
    terminal: Option<Terminal>,
    policy_pins: Vec<Limits>,
    bundle_pins: Vec<BundlePinned>,
    invocation: Option<String>,
    slots: BTreeMap<SlotKey, Slot>,
    /// `cost.call{status: incomplete}` pre-records: call id → first seq.
    prerecorded: BTreeMap<String, Seq>,
    provider_retry_max: Option<u32>,
    tasks: BTreeMap<String, TaskAttempts>,
    tree: Option<(String, Vec<String>, bool)>,
    verified: BTreeSet<String>,
}

fn success_slot_kind(kind: CostKind) -> ProviderKind {
    match kind {
        CostKind::Worker | CostKind::Host => ProviderKind::Worker,
        CostKind::Reviewer => ProviderKind::Reviewer,
        CostKind::Router => ProviderKind::Planner,
    }
}

/// A successful observation that may close a slot's recovery generation.
struct Success<'a> {
    kind: ProviderKind,
    invocation: Option<String>,
    task: Option<String>,
    call_id: Option<&'a str>,
    attempt: Option<u64>,
}

impl State {
    /// The pinned policy, if the ledger pins it exactly once.
    fn policy(&self) -> Option<Policy> {
        match (self.policy_pins.as_slice(), self.bundle_pins.as_slice()) {
            ([limits], [bundle]) => Some(Policy {
                limits: limits.clone(),
                stacks: bundle.profile.stacks.clone(),
                verify_stacks: bundle.profile.policy.verify.stacks,
            }),
            _ => None,
        }
    }

    /// Whether the record observes an attempt older than the task's latest
    /// reserved one (fencing, §4.2).
    fn superseded(&self, record: &Record) -> bool {
        match (&record.task, record.attempt) {
            (Some(task), Some(attempt)) => self
                .tasks
                .get(task)
                .is_some_and(|t| attempt < t.latest_attempt),
            _ => false,
        }
    }

    fn succeed(&mut self, success: Success<'_>) {
        let key = (success.invocation, success.kind, success.task);
        let Some(slot) = self.slots.get_mut(&key) else {
            return;
        };
        if let Some(id) = success.call_id {
            if slot.error_calls.contains(id) {
                return;
            }
            // A call spawned before the error is not its retry.
            if self
                .prerecorded
                .get(id)
                .is_some_and(|seq| *seq < slot.last_seq)
            {
                return;
            }
        }
        // §32.2 (6): the whole Option must match — an observation whose
        // attempt is missing (or differs) cannot be attributed to the
        // failed call and is not a success.
        if success.attempt != slot.last_attempt {
            return;
        }
        slot.errors = 0;
        slot.category = None;
        slot.retry_after_s = None;
    }

    /// Fold one record.
    pub fn apply(&mut self, record: &Record) {
        match &record.payload {
            Payload::RunDone(_) => self.terminal = Some(Terminal::Done),
            Payload::RunAborted(_) => self.terminal = Some(Terminal::Aborted),
            Payload::PolicyPinned(limits) => self.policy_pins.push(limits.clone()),
            Payload::BundlePinned(bundle) => self.bundle_pins.push(bundle.clone()),
            Payload::NodeEntered(entered) => self.invocation = Some(entered.invocation.clone()),
            Payload::EdgeTaken(edge) => self.invocation = Some(edge.to_invocation.clone()),
            Payload::ProviderError(error) => {
                if error.category.consumes_attempt() || self.superseded(record) {
                    return;
                }
                let key = (self.invocation.clone(), error.kind, record.task.clone());
                let slot = self.slots.entry(key).or_default();
                slot.errors = slot.errors.saturating_add(1);
                slot.last_seq = record.seq;
                slot.last_attempt = record.attempt;
                slot.category = Some(error.category);
                slot.retry_after_s = error.retry_after_s;
                slot.error_calls.insert(error.call_id.clone());
            }
            Payload::CostCall(call) => match call.status {
                CostStatus::Incomplete => {
                    self.prerecorded
                        .entry(call.call_id.clone())
                        .or_insert(record.seq);
                }
                CostStatus::Observed | CostStatus::ObservedFromTranscript
                    if !self.superseded(record) =>
                {
                    self.succeed(Success {
                        kind: success_slot_kind(call.kind),
                        invocation: call
                            .node_invocation
                            .clone()
                            .or_else(|| self.invocation.clone()),
                        task: record.task.clone(),
                        call_id: Some(&call.call_id),
                        attempt: call.attempt.or(record.attempt),
                    });
                }
                _ => {}
            },
            Payload::WorkerExited(exited)
                if exited.cause == WorkerExitCause::Completed && !self.superseded(record) =>
            {
                self.succeed(Success {
                    kind: ProviderKind::Worker,
                    invocation: self.invocation.clone(),
                    task: record.task.clone(),
                    call_id: None,
                    attempt: record.attempt,
                });
            }
            Payload::PolicyOverride(over) if over.effective && over.key == "provider_retry.max" => {
                if let Some(max) = over.value.as_u64() {
                    self.provider_retry_max = Some(u32::try_from(max).unwrap_or(u32::MAX));
                }
            }
            Payload::AttemptReserved(reserved) => {
                let entry = self.tasks.entry(reserved.task.clone()).or_default();
                if entry.invocation != self.invocation {
                    entry.invocation = self.invocation.clone();
                    entry.retries = 0;
                }
                if reserved.cause == AttemptCause::Retry {
                    entry.retries = entry.retries.saturating_add(1);
                }
                entry.latest_attempt = entry.latest_attempt.max(reserved.attempt);
                entry.failed = false;
            }
            Payload::TaskFailed(_) => {
                if let Some(task) = &record.task
                    && let Some(entry) = self.tasks.get_mut(task)
                    && record.attempt.is_none_or(|a| a == entry.latest_attempt)
                {
                    entry.failed = true;
                }
            }
            Payload::EvidenceTree(tree) if tree.sha == tree.diff.target_oid => {
                self.tree = Some((
                    tree.diff.target_oid.clone(),
                    tree.changed_paths.clone(),
                    tree.changed_paths_truncated,
                ));
            }
            Payload::EvidenceVerify(verify)
                if verify.tree_hash == verify.sha
                    && matches!(verify.result, VerifyResult::Green | VerifyResult::Fail) =>
            {
                self.verified.insert(verify.sha.clone());
            }
            _ => {}
        }
    }

    /// The Decision for the folded prefix.
    pub fn decide(&self) -> Decision {
        match self.terminal {
            Some(Terminal::Done) => return Decision::Done,
            Some(Terminal::Aborted) => {
                return Decision::Wait {
                    on: WaitOn::RunAborted,
                };
            }
            None => {}
        }
        let Some(policy) = self.policy() else {
            return Decision::Blocked(Blocked::BundleInvalid);
        };
        if let Some(slot) = self
            .slots
            .iter()
            .filter(|((invocation, _, _), s)| *invocation == self.invocation && s.errors > 0)
            .map(|(_, s)| s)
            .max_by_key(|s| s.last_seq)
        {
            let retry = &policy.limits.provider_retry;
            let max = self.provider_retry_max.unwrap_or(retry.max);
            let index = (slot.errors as usize - 1).min(retry.backoff_s.len().saturating_sub(1));
            let backoff = retry.backoff_s.get(index).copied();
            return Decision::Blocked(Blocked::ProviderUnavailable {
                category: slot.category.unwrap_or(ProviderCategory::Unknown),
                retry_after: slot.retry_after_s.or(backoff),
                exhausted: slot.errors > max,
            });
        }
        if self
            .tasks
            .values()
            .any(|t| t.failed && t.retries >= policy.limits.max_attempts)
        {
            return Decision::Blocked(Blocked::AttemptCap);
        }
        if let Some((sha, paths, truncated)) = &self.tree
            && !self.verified.contains(sha)
        {
            return Decision::Verify {
                sha: sha.clone(),
                stacks: affected(&policy.stacks, paths, *truncated, policy.verify_stacks),
            };
        }
        Decision::Wait {
            on: WaitOn::NoHandler,
        }
    }
}

/// The Decision of a read ledger: the read error wins (damage is never
/// read as an empty or shorter run).
pub fn decide_read(read: &Read) -> Decision {
    match &read.error {
        Some(ReadError::Corrupt { .. }) => Decision::Blocked(Blocked::LedgerCorrupt),
        Some(ReadError::SchemaAhead { .. }) => Decision::Blocked(Blocked::SchemaAhead),
        None => {
            let mut state = State::default();
            for record in &read.ledger.records {
                state.apply(record);
            }
            state.decide()
        }
    }
}

/// `next(ledger bytes)` — the policy is the ledger's pins.
pub fn next(bytes: &[u8], run: &str) -> Decision {
    decide_read(&read(bytes, run))
}

/// The Decision after each record of the valid prefix (index i = after
/// record i+1).
pub fn column(records: &[Record]) -> Vec<Decision> {
    let mut state = State::default();
    records
        .iter()
        .map(|record| {
            state.apply(record);
            state.decide()
        })
        .collect()
}

/// Whether `continue` must append `run.blocked` for `decision`: it is
/// blocked and the ledger does not already record it as the standing
/// Decision (§6: the same Decision repeated is not re-recorded; a new
/// blocked episode is).
pub fn needs_blocked_record(records: &[Record], column: &[Decision], decision: &Decision) -> bool {
    let Decision::Blocked(blocked) = decision else {
        return false;
    };
    let last = records
        .iter()
        .rposition(|r| matches!(r.payload, Payload::RunBlocked(_)));
    match last {
        None => true,
        Some(index) => {
            let Payload::RunBlocked(recorded) = &records[index].payload else {
                unreachable!("position matched a run.blocked record")
            };
            recorded != blocked || column[index..].iter().any(|d| d != decision)
        }
    }
}
