//! `next(ledger, policy) -> Decision` (design §6; INV-1·INV-2).
//!
//! A pure fold of the validated records followed by a fixed-priority
//! decision. This stage carries the skeleton the INV properties need — the
//! graph interpreter (§10: handler dispatch, collectors, fuel, `@blocked`)
//! arrives with feat/1-cost-graph and replaces the `wait(no_handler)` arm.
//!
//! Inputs are the record payloads and the pinned policy only. `ts`, `actor`
//! (host, session, user) and every observation label are never read.

use alloc::collections::{BTreeMap, BTreeSet};
use alloc::string::String;
use alloc::vec::Vec;

use crate::decision::{Blocked, Decision, WaitOn};
use crate::ledger::{Read, ReadError, Record, read};
use crate::policy::Policy;
use crate::record::{AttemptCause, CostKind, CostStatus, Payload, VerifyResult};
use crate::stacks::affected;
use crate::taxonomy::{ProviderCategory, ProviderKind, WorkerExitCause};

/// `(invocation, provider kind, task)` — one provider-retry slot (G-P1).
type SlotKey = (Option<String>, ProviderKind, Option<String>);

#[derive(Clone, Debug, Default)]
struct Slot {
    /// Non-consuming errors since the last successful observation: the
    /// count of the current recovery generation.
    errors: u32,
    last_seq: u64,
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
    invocation: Option<String>,
    slots: BTreeMap<SlotKey, Slot>,
    provider_retry_max: Option<u32>,
    tasks: BTreeMap<String, TaskAttempts>,
    tree: Option<(String, Vec<String>, bool)>,
    verified: BTreeSet<String>,
}

fn record_task(record: &Record) -> Option<String> {
    record.task.clone()
}

fn success_slot_kind(kind: CostKind) -> ProviderKind {
    match kind {
        CostKind::Worker | CostKind::Host => ProviderKind::Worker,
        CostKind::Reviewer => ProviderKind::Reviewer,
        CostKind::Router => ProviderKind::Planner,
    }
}

impl State {
    fn succeed(&mut self, kind: ProviderKind, task: Option<String>, call_id: Option<&str>) {
        let key = (self.invocation.clone(), kind, task);
        if let Some(slot) = self.slots.get_mut(&key) {
            if call_id.is_some_and(|id| slot.error_calls.contains(id)) {
                return;
            }
            slot.errors = 0;
            slot.category = None;
            slot.retry_after_s = None;
        }
    }

    /// Fold one record.
    pub fn apply(&mut self, record: &Record) {
        match &record.payload {
            Payload::RunDone(_) => self.terminal = Some(Terminal::Done),
            Payload::RunAborted(_) => self.terminal = Some(Terminal::Aborted),
            Payload::NodeEntered(entered) => self.invocation = Some(entered.invocation.clone()),
            Payload::EdgeTaken(edge) => self.invocation = Some(edge.to_invocation.clone()),
            Payload::ProviderError(error) => {
                if error.category.consumes_attempt() {
                    return;
                }
                let key = (self.invocation.clone(), error.kind, record_task(record));
                let slot = self.slots.entry(key).or_default();
                slot.errors = slot.errors.saturating_add(1);
                slot.last_seq = record.seq;
                slot.category = Some(error.category);
                slot.retry_after_s = error.retry_after_s;
                slot.error_calls.insert(error.call_id.clone());
            }
            Payload::CostCall(call) => {
                if matches!(
                    call.status,
                    CostStatus::Observed | CostStatus::ObservedFromTranscript
                ) {
                    self.succeed(
                        success_slot_kind(call.kind),
                        record_task(record),
                        Some(&call.call_id),
                    );
                }
            }
            Payload::WorkerExited(exited) if exited.cause == WorkerExitCause::Completed => {
                self.succeed(ProviderKind::Worker, record_task(record), None);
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
                entry.latest_attempt = reserved.attempt;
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
            Payload::EvidenceTree(tree) => {
                self.tree = Some((
                    tree.diff.target_oid.clone(),
                    tree.changed_paths.clone(),
                    tree.changed_paths_truncated,
                ));
            }
            Payload::EvidenceVerify(verify) if verify.result != VerifyResult::Incomplete => {
                self.verified.insert(verify.sha.clone());
            }
            _ => {}
        }
    }

    /// The Decision for the folded prefix.
    pub fn decide(&self, policy: &Policy) -> Decision {
        match self.terminal {
            Some(Terminal::Done) => return Decision::Done,
            Some(Terminal::Aborted) => {
                return Decision::Wait {
                    on: WaitOn::RunAborted,
                };
            }
            None => {}
        }
        if let Some(slot) = self
            .slots
            .values()
            .filter(|s| s.errors > 0)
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
pub fn decide_read(read: &Read, policy: &Policy) -> Decision {
    match &read.error {
        Some(ReadError::Corrupt { .. }) => Decision::Blocked(Blocked::LedgerCorrupt),
        Some(ReadError::SchemaAhead { .. }) => Decision::Blocked(Blocked::SchemaAhead),
        None => {
            let mut state = State::default();
            for record in &read.ledger.records {
                state.apply(record);
            }
            state.decide(policy)
        }
    }
}

/// `next(ledger bytes, policy)`.
pub fn next(bytes: &[u8], run: &str, policy: &Policy) -> Decision {
    decide_read(&read(bytes, run), policy)
}

/// The Decision after each record of the valid prefix (index i = after
/// record i+1).
pub fn column(records: &[Record], policy: &Policy) -> Vec<Decision> {
    let mut state = State::default();
    records
        .iter()
        .map(|record| {
            state.apply(record);
            state.decide(policy)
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
