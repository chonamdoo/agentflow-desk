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

/// `(sha, stack_id)` of an `evidence.verify` receipt.
/// `(sha, stack_id, tree_hash)` of an `evidence.verify` receipt.
type VerifyKey = (String, Option<String>, String);
/// `(seq, result, reason)` of the latest receipt for a [`VerifyKey`].
type VerifySeen = (Seq, VerifyResult, Option<String>);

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
    /// The latest clean `evidence.tree`: `(sha, changed_paths, truncated)`.
    /// A dirty latest observation clears it (an uncommitted change is
    /// never evidenced, §9).
    /// `(sha, changed_paths, truncated, tree_hash)`; a tree at the base
    /// (HEAD back at `integration_base_oid`) clears it too (v2.10.13).
    tree: Option<(String, Vec<String>, bool, Option<String>)>,
    /// The latest `evidence.verify` per `(sha, stack_id)` whose `tree_hash`
    /// is its `sha` (INV-5): `(seq, result, reason)`. `stack_id: null` is a
    /// receipt for every stack of the pin.
    verify: BTreeMap<VerifyKey, VerifySeen>,
    leader: LeaderAxes,
    /// Integration workspaces whose latest `ws.observed` is `absent` or
    /// `replaced` (§7.1 D-M16: the int ws itself is gone).
    lost_ws: BTreeSet<String>,
    integration_ws: BTreeSet<String>,
    /// The latest `bundle.observed` is not `same` (#224, v2.10.10).
    bundle_bad: bool,
    /// The latest leader fact is `leader.unmeasured` (#111, v2.10.10).
    leader_unmeasured: bool,
}

/// The three leader axes as the ledger records them (§7.2): the baseline is
/// the first `leader.observed` (written by `start`) and the security digest
/// `run.created` pins; an `approval.leader_drift_ack` of a recorded report
/// re-baselines the status axis to exactly that report (#169).
#[derive(Clone, Debug, Default)]
struct LeaderAxes {
    pinned_security: Option<String>,
    baseline_security: Option<String>,
    baseline_report: Option<String>,
    /// `observation_seq → report_digest` of every recorded observation.
    reports: BTreeMap<u64, String>,
    latest: Option<crate::record::LeaderObserved>,
}

impl LeaderAxes {
    fn blocked(&self) -> Option<Blocked> {
        let latest = self.latest.as_ref()?;
        let security = self
            .pinned_security
            .as_ref()
            .or(self.baseline_security.as_ref())?;
        if latest.security_digest != *security {
            return Some(Blocked::RepoMetadataTampered);
        }
        if let Some(kind) = latest.head_drift {
            return Some(Blocked::LeaderHeadDrift { kind });
        }
        if self.baseline_report.as_ref() != Some(&latest.report_digest) {
            return Some(Blocked::LeaderStatusDrift);
        }
        None
    }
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
            Payload::RunCreated(created) => {
                self.leader.pinned_security = created.security_digest.clone();
            }
            Payload::LeaderObserved(observed) => {
                if self.leader.latest.is_none() {
                    self.leader.baseline_security = Some(observed.security_digest.clone());
                    self.leader.baseline_report = Some(observed.report_digest.clone());
                }
                self.leader
                    .reports
                    .insert(observed.observation_seq, observed.report_digest.clone());
                self.leader.latest = Some(observed.clone());
                self.leader_unmeasured = false;
            }
            Payload::LeaderUnmeasured(_) => self.leader_unmeasured = true,
            Payload::BundleObserved(observed) => {
                self.bundle_bad = observed.state != crate::record::BundleState::Same;
            }
            Payload::ApprovalLeaderDriftAck(ack) => {
                if self.leader.reports.get(&ack.observation_seq) == Some(&ack.report_digest) {
                    self.leader.baseline_report = Some(ack.report_digest.clone());
                }
            }
            Payload::WsAllocated(ws) if ws.kind == crate::record::WsKind::Integration => {
                self.integration_ws.insert(ws.ws.clone());
                self.lost_ws.remove(&ws.ws);
            }
            Payload::WsReleased(ws) => {
                self.integration_ws.remove(&ws.ws);
                self.lost_ws.remove(&ws.ws);
            }
            Payload::WsObserved(observed) if self.integration_ws.contains(&observed.ws) => {
                match observed.state {
                    crate::record::WsState::Present => {
                        self.lost_ws.remove(&observed.ws);
                    }
                    crate::record::WsState::Absent | crate::record::WsState::Replaced => {
                        self.lost_ws.insert(observed.ws.clone());
                    }
                }
            }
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
                let pending = tree.clean && tree.diff.target_oid != tree.diff.base_oid;
                self.tree = pending.then(|| {
                    (
                        tree.diff.target_oid.clone(),
                        tree.changed_paths.clone(),
                        tree.changed_paths_truncated,
                        tree.tree_hash.clone(),
                    )
                });
            }
            Payload::EvidenceVerify(verify) => {
                self.verify.insert(
                    (
                        verify.sha.clone(),
                        verify.stack_id.clone(),
                        verify.tree_hash.clone(),
                    ),
                    (record.seq, verify.result, verify.reason.clone()),
                );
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
        if self.bundle_bad {
            return Decision::Blocked(Blocked::BundleInvalid);
        }
        if !self.lost_ws.is_empty() {
            return Decision::Blocked(Blocked::ClaimMissing);
        }
        if self.leader_unmeasured {
            return Decision::Blocked(Blocked::DriftUnmeasured);
        }
        if let Some(blocked) = self.leader.blocked() {
            return Decision::Blocked(blocked);
        }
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
        if let Some((sha, unsettled, blocked)) = self.verify_state(&policy) {
            if let Some(blocked) = blocked {
                return Decision::Blocked(blocked);
            }
            if !unsettled.is_empty() {
                return Decision::Verify {
                    sha,
                    stacks: unsettled,
                };
            }
        }
        Decision::Wait {
            on: WaitOn::NoHandler,
        }
    }

    /// The verify state of the latest clean tree: `(sha, stacks without a
    /// route-key result, the blocked reason a non-key result holds)`.
    ///
    /// `green`·`fail` are route keys (settled; a flaky `fail` stays `fail`,
    /// §9 G-P10). Everything else is re-evaluated by `continue` and never
    /// consumes an attempt: no result or `incomplete` → verify;
    /// `unavailable` → `gate_unavailable` (#382); `invalid(checkout_changed)`
    /// → `verify_invalid`, `invalid(metadata_changed)` →
    /// `repo_metadata_tampered` (§9 bracket); `error` → the `core-stage1`
    /// `verify.error → @blocked` route, `graph_declared{verify, error}`
    /// (§10.3 G-P10).
    fn verify_state(&self, policy: &Policy) -> Option<(String, Vec<String>, Option<Blocked>)> {
        let (sha, paths, truncated, tree_hash) = self.tree.as_ref()?;
        // INV-5: a receipt counts only for the tree it observed — the tree's
        // own `tree_hash` (v2.10.13), or `sha` for a tree recorded without one.
        let observed = tree_hash.clone().unwrap_or_else(|| sha.clone());
        let stacks = affected(&policy.stacks, paths, *truncated, policy.verify_stacks);
        let mut unsettled = Vec::new();
        let mut blocked: Option<(u8, Blocked)> = None;
        for id in stacks {
            let own = self
                .verify
                .get(&(sha.clone(), Some(id.clone()), observed.clone()));
            let any = self.verify.get(&(sha.clone(), None, observed.clone()));
            let latest = match (own, any) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            let held = match latest {
                Some((_, VerifyResult::Green | VerifyResult::Fail, _)) => continue,
                None | Some((_, VerifyResult::Incomplete, _)) => {
                    unsettled.push(id);
                    continue;
                }
                Some((_, VerifyResult::Invalid, reason))
                    if reason.as_deref() == Some("metadata_changed") =>
                {
                    (0, Blocked::RepoMetadataTampered)
                }
                Some((_, VerifyResult::Unavailable, _)) => (1, Blocked::GateUnavailable),
                Some((_, VerifyResult::Invalid, _)) => (2, Blocked::VerifyInvalid),
                Some((_, VerifyResult::Error, _)) => (
                    3,
                    Blocked::GraphDeclared {
                        node: String::from("verify"),
                        key: String::from("error"),
                    },
                ),
            };
            unsettled.push(id);
            if blocked.as_ref().is_none_or(|(rank, _)| held.0 < *rank) {
                blocked = Some(held);
            }
        }
        Some((sha.clone(), unsettled, blocked.map(|(_, b)| b)))
    }

    /// The verify `continue` should run now: the latest clean tree's sha and
    /// its stacks without a route-key result (also when a non-key result
    /// blocks: those are re-evaluated by re-running, §6 재평가형).
    pub fn verify_job(&self) -> Option<(String, Vec<String>)> {
        let policy = self.policy()?;
        let (sha, unsettled, _) = self.verify_state(&policy)?;
        (!unsettled.is_empty()).then_some((sha, unsettled))
    }
}

/// The verify `continue` should run for `records` (see [`State::verify_job`]).
pub fn verify_job(records: &[Record]) -> Option<(String, Vec<String>)> {
    let mut state = State::default();
    for record in records {
        state.apply(record);
    }
    state.verify_job()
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::seal_genesis;
    use crate::seal_next;
    use alloc::vec;
    use serde_json::{Map, Value, json};

    const RUN: &str = "0192f3a4-5b6c-7000-8000-000000000001";

    fn rec(kind: &str, payload: Value) -> Map<String, Value> {
        json!({"ts": "t", "type": kind, "run": RUN, "schema": 1,
               "actor": {"kind": "controller"}, "payload": payload})
        .as_object()
        .unwrap()
        .clone()
    }

    fn observed(
        n: u64,
        head: &str,
        report: &str,
        security: &str,
        drift: Option<&str>,
    ) -> Map<String, Value> {
        let mut p = json!({"observation_seq": n, "head": {"old": "a", "new": head, "branch": "refs/heads/main"},
                           "status_paths": [], "security_digest": security, "report_digest": report});
        if let Some(d) = drift {
            p["head_drift"] = json!(d);
        }
        rec("leader.observed", p)
    }

    fn ledger(extra: Vec<Map<String, Value>>) -> Vec<u8> {
        let created = rec(
            "run.created",
            json!({
            "kit_version": "x", "render_format": "r", "pricing_digest": "d", "prompt_protocol_digest": "d",
            "providers": [], "host_compat": {"host": "claude", "registered": true, "roles": []},
            "enforcement": "none", "integration_base_oid": "a", "cost": {"coverage": "c"},
            "security_digest": "S"}),
        );
        let limits = rec(
            "policy.pinned",
            json!({
            "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3, "max_plan_submissions": 5,
            "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
            "provider_retry": {"max": 3, "backoff_s": [1]}, "verify": {"rerun_on_fail": 1},
            "changed_paths_max": 10}),
        );
        let bundle = rec(
            "bundle.pinned",
            json!({
            "graph": {"id": "g", "version": 1, "digest_source": "d", "digest_expanded": "d",
                      "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
                      "loader_format": "1", "source": null, "eval_status": "candidate", "selected_by": "explicit"},
            "team": null, "skills": {}, "skills_placements": {},
            "profile": {"stacks": [], "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d", "stacks_declaration_digest": "d", "effective_digest": "d"}}),
        );
        let mut bytes = seal_genesis(RUN, created).unwrap();
        for r in [
            vec![limits, bundle, observed(1, "h1", "R1", "S", None)],
            extra,
        ]
        .concat()
        {
            let line = seal_next(&bytes, RUN, r).unwrap();
            bytes.extend_from_slice(&line);
        }
        bytes
    }

    fn blocked(bytes: &[u8]) -> Option<Blocked> {
        match next(bytes, RUN) {
            Decision::Blocked(b) => Some(b),
            _ => None,
        }
    }

    #[test]
    fn the_three_leader_axes_come_from_recorded_observations_only() {
        assert_eq!(blocked(&ledger(vec![])), None);
        // A recorded fast-forward (no drift) moves nothing.
        assert_eq!(
            blocked(&ledger(vec![observed(2, "h2", "R1", "S", None)])),
            None
        );
        assert_eq!(
            blocked(&ledger(vec![observed(2, "h2", "R2", "S", None)])),
            Some(Blocked::LeaderStatusDrift)
        );
        assert_eq!(
            blocked(&ledger(vec![observed(2, "h2", "R1", "S", Some("non_ff"))])),
            Some(Blocked::LeaderHeadDrift {
                kind: crate::taxonomy::HeadDriftKind::NonFf
            })
        );
        assert_eq!(
            blocked(&ledger(vec![observed(2, "h1", "R2", "T", None)])),
            Some(Blocked::RepoMetadataTampered)
        );
        // Restoring the reported state resolves the axis.
        assert_eq!(
            blocked(&ledger(vec![
                observed(2, "h1", "R2", "S", None),
                observed(3, "h1", "R1", "S", None)
            ])),
            None
        );
    }

    #[test]
    fn an_ack_rebaselines_exactly_the_reported_status() {
        let ack = |n: u64, digest: &str| {
            rec(
                "approval.leader_drift_ack",
                json!({
                "authorized_by": {"kind": "human", "channel": "chat"}, "recorded_by": {"kind": "agent"},
                "observation_seq": n, "report_digest": digest}),
            )
        };
        let acked = ledger(vec![observed(2, "h1", "R2", "S", None), ack(2, "R2")]);
        assert_eq!(blocked(&acked), None);
        // An ack naming a report that was never recorded approves nothing.
        let forged = ledger(vec![observed(2, "h1", "R2", "S", None), ack(2, "R9")]);
        assert_eq!(blocked(&forged), Some(Blocked::LeaderStatusDrift));
        // A later change after the ack is drift again.
        let later = ledger(vec![
            observed(2, "h1", "R2", "S", None),
            ack(2, "R2"),
            observed(3, "h1", "R3", "S", None),
        ]);
        assert_eq!(blocked(&later), Some(Blocked::LeaderStatusDrift));
    }

    #[test]
    fn a_lost_int_ws_is_claim_missing() {
        let ws = rec(
            "ws.allocated",
            json!({"ws": "int-x", "kind": "integration", "path": "/p",
                                            "branch": "refs/heads/int-x", "base_oid": "a", "host_registrations": null}),
        );
        let gone = rec(
            "ws.observed",
            json!({"ws": "int-x", "state": "absent", "identity": ""}),
        );
        let back = rec(
            "ws.observed",
            json!({"ws": "int-x", "state": "present", "identity": "e"}),
        );
        assert_eq!(
            blocked(&ledger(vec![ws.clone(), gone.clone()])),
            Some(Blocked::ClaimMissing)
        );
        assert_eq!(blocked(&ledger(vec![ws, gone, back])), None);
    }

    #[test]
    fn observation_facts_block_from_the_ledger() {
        let bundle = |state: &str| rec("bundle.observed", json!({"state": state, "digest": null}));
        assert_eq!(
            blocked(&ledger(vec![bundle("mismatch")])),
            Some(Blocked::BundleInvalid)
        );
        assert_eq!(
            blocked(&ledger(vec![bundle("missing")])),
            Some(Blocked::BundleInvalid)
        );
        assert_eq!(
            blocked(&ledger(vec![bundle("missing"), bundle("same")])),
            None
        );
        let unmeasured = rec("leader.unmeasured", json!({"reason": "git_failed"}));
        assert_eq!(
            blocked(&ledger(vec![unmeasured.clone()])),
            Some(Blocked::DriftUnmeasured)
        );
        assert_eq!(
            blocked(&ledger(vec![
                unmeasured,
                observed(2, "h1", "R1", "S", None)
            ])),
            None
        );
    }
}
