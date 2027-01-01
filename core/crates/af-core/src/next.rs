//! `next(ledger) -> Decision` — the graph interpreter (design §6, §10;
//! INV-1·INV-2).
//!
//! A pure fold of the validated records followed by a fixed-priority
//! decision. The policy is the ledger's own pins (`policy.pinned`,
//! `bundle.pinned`, once each) and the pinned expanded graph: the kit's
//! built-in graph named by `bundle.pinned.graph.{id, version}` whose
//! expansion digest is the pinned `digest_expanded` (V19, #224 — any other
//! pin is `blocked(bundle_invalid)`, never a kit default or the latest
//! definition). `next()` reads ledger bytes and nothing else.
//!
//! Order: terminal (`run.done` → `done`, `run.aborted` → `wait{run_aborted}`)
//! → the observation blocks the ledger records (bundle copy, int ws, leader
//! axes, #224·#111·§7.2) → `provider_unavailable` of the active invocation
//! (G-P1) → `graph_fuel` → the active invocation's kind handler, which
//! answers `need(action)`, `block(reason)`, `wait` or `emit(key)`. An emitted
//! key takes the one edge `(node, key)` of the expansion: `@blocked` →
//! `graph_declared{node, key}`, a rework edge past its collector's
//! `rounds_max` → the cap of the from kind (`review_cap`·
//! `plan_revs_exhausted`·`rework_cap`, #178), anything else → `advance`
//! (`continue` appends the one `edge.taken`). `blocked` is never a stored
//! flag: every handler recomputes it from the facts (§10.1).
//!
//! State facts bind at entry (`inputs{}`); receipts (`evidence.*`) count only
//! inside the invocation's window (after its entry) — a re-entered node never
//! reads the previous round's receipts (#3); observations are read by the
//! active handler. `ts`, `actor` (host, session, user) and every observation
//! label are never read. Observations of a superseded attempt are fenced out
//! (§4.2, INV-4), and a receipt whose `tree_hash` is not its `sha` is never
//! adopted (INV-5).

use alloc::borrow::ToOwned;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use serde::Serialize;
use serde_json::Value;

use crate::decision::{Blocked, Decision, WaitOn};
use crate::graph::{self, BLOCKED, Class, Expanded, Kind};
use crate::ledger::{Read, ReadError, Record, read};
use crate::policy::{Limits, Policy};
use crate::record::{
    AttemptCause, BundlePinned, CostKind, CostStatus, DeltaKind, ManagedAllocated, ManagedStarted,
    ManagedStopped, Payload, ProviderError, ReviewVerdict, Seq, SpecCheckResult, SpecItem,
    UnknownReason, VerifierKind, VerifyResult,
};
use crate::stacks::affected;
use crate::taxonomy::{PlanRejectedReason, ProviderCategory, ProviderKind, WorkerExitCause};

/// `(invocation, provider kind, task)` — one provider-retry slot (G-P1,
/// v2.10 §32.2 (6)).
type SlotKey = (Option<String>, ProviderKind, Option<String>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Recovery {
    #[default]
    Backoff,
    Person(ProviderCategory),
}

impl Recovery {
    fn of(error: &ProviderError) -> Self {
        match (error.kind, error.category) {
            (ProviderKind::Reviewer, ProviderCategory::Auth) if error.provider_reported() => {
                Self::Person(error.category)
            }
            _ => Self::Backoff,
        }
    }

    fn after(self, next: Self) -> Self {
        match next {
            Self::Person(_) => next,
            Self::Backoff => self,
        }
    }
}

#[derive(Clone, Debug, Default)]
struct Slot {
    /// Non-consuming errors since the last successful observation: the
    /// count of the current recovery generation.
    errors: u32,
    last_seq: Seq,
    person_seq: Option<Seq>,
    last_attempt: Option<u64>,
    category: Option<ProviderCategory>,
    retry_after_s: Option<u64>,
    recovery: Recovery,
    error_calls: BTreeSet<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Terminal {
    Done,
    Aborted,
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
    reports: Vec<(u64, String)>,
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

/// One node invocation: entered by `node.entered` or as the target of an
/// `edge.taken` (§5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invocation {
    pub id: String,
    pub path: String,
    /// The seq of the record that entered it (its window starts after).
    pub entered: Seq,
    /// The state facts bound at entry (`inputs{type: seq}`).
    pub inputs: BTreeMap<String, Seq>,
    /// The class of the edge that entered it (`None`: `node.entered`).
    pub via: Option<crate::record::EdgeClass>,
}

/// The `edge.taken` `continue` appends for an `advance` Decision.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct EdgePlan {
    pub from_invocation: String,
    pub from_path: String,
    pub key: String,
    pub facts: Vec<Seq>,
    pub to_path: String,
    pub to_invocation: String,
    pub class: Class,
    pub collector: Option<String>,
    pub round: Option<u64>,
    /// The run's revision count this edge makes (`class: revision` only).
    pub revision: Option<u64>,
    pub inputs: BTreeMap<String, Seq>,
    /// The task of a task instance's edge (proposal parallel-fanout §3.5):
    /// the record's `task` envelope. `None` for every run-scope edge.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
}

/// What the active handler needs `continue` to do besides appending an edge.
#[derive(Clone, Debug, PartialEq, Eq)]
#[allow(clippy::large_enum_variant)]
pub enum Effect {
    None,
    /// `advance`: append the edge (after `spec.checked` for a `spec_check`
    /// node and `node.adopted` for the receipts it used).
    Edge {
        edge: EdgePlan,
        spec_checked: Option<(SpecCheckResult, Vec<String>)>,
        adopted: Vec<(Seq, String)>,
        /// A task instance's `verify.green → exit(evidenced)`: the
        /// controller's `task.evidenced{sha}` of `(task, attempt)`, written
        /// before the edge (proposal parallel-fanout §2: no agent marks a
        /// task complete; this is computed from the task verify receipt).
        evidenced: Option<(String, u64)>,
    },
    /// `fan_out`: enter a task instance at its subgraph entry
    /// (`node.entered{scope: task, task, cause: instance|retry}`).
    Enter {
        task: String,
        invocation: String,
        path: String,
        kind: String,
        cause: crate::record::EntryCause,
        inputs: BTreeMap<String, Seq>,
    },
    /// `spawn` of an `agent_step` invocation: reserve this attempt.
    Reserve {
        task: String,
        attempt: u64,
        cause: AttemptCause,
        invocation: String,
    },
    /// `render` for `(invocation, attempt)`.
    Render {
        invocation: String,
        path: String,
        attempt: Option<(String, u64)>,
    },
    /// A `spec` invocation entered by a revision edge (R11 §5.1): append
    /// `spec.baselined{rev, cause: revision, from, artifact_path,
    /// artifact_digest, items}` for the confirmed rev, then emit.
    Baseline {
        rev: u64,
        from: Seq,
        artifact_path: String,
        artifact_digest: String,
        items: Vec<SpecItem>,
    },
    /// `done` with its premise met: adopt the receipts and append `run.done`
    /// (`report`: no run-external effect, proposal figure-out-graph §3.3).
    Done {
        invocation: String,
        sha: String,
        adopted: Vec<(Seq, String)>,
        disposition: graph::Disposition,
    },
}

/// The report an `approval` node shows and waits on (proposal
/// figure-out-graph §3.4): the `evidence.findings` its entering edge was
/// taken on. `continue --approve|--reject <token>` binds to `sha256`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ApprovalDue {
    pub invocation: String,
    pub node: String,
    pub findings_seq: Seq,
    pub sha: String,
    pub blob_oid: Option<String>,
    pub bytes: u64,
    pub sha256: String,
}

/// The Decision and the effect `continue` carries out for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Next {
    pub decision: Decision,
    pub effect: Effect,
}

impl Next {
    fn just(decision: Decision) -> Next {
        Next {
            decision,
            effect: Effect::None,
        }
    }
}

#[allow(clippy::large_enum_variant)]
enum Step {
    Need(Decision, Effect),
    Block(Blocked),
    Wait(WaitOn),
    Emit {
        key: &'static str,
        facts: Vec<Seq>,
        adopted: Vec<(Seq, String)>,
        spec_checked: Option<(SpecCheckResult, Vec<String>)>,
    },
}

/// The fold state of a ledger prefix.
#[derive(Clone, Debug, Default)]
pub struct State {
    records: Vec<Record>,
    terminal: Option<Terminal>,
    paused: bool,
    /// `run.created.principal == ci` (`--no-approval`, D10): a pending
    /// spec delta has no one to confirm it (`approval_unavailable`).
    ci_principal: bool,
    policy_pins: Vec<Limits>,
    bundle_pins: Vec<BundlePinned>,
    /// Every invocation in entry order; the last is the active one.
    invocations: Vec<Invocation>,
    slots: BTreeMap<SlotKey, Slot>,
    /// `cost.call{status: incomplete}` pre-records: call id → first seq.
    prerecorded: BTreeMap<String, Seq>,
    /// Effective `policy.override` values by key (§6: the latest
    /// `effective: true` per enumerated key wins over the pin).
    overrides: BTreeMap<String, u64>,
    /// The latest reserved attempt per task (fencing, §4.2).
    latest_attempt: BTreeMap<String, u64>,
    /// `approval.revision_cap_ack` records: `(revision_count, delta_digest)`.
    revision_acks: Vec<(u64, String)>,
    leader: LeaderAxes,
    /// Integration workspaces whose latest `ws.observed` is `absent` or
    /// `replaced` (§7.1 D-M16: the int ws itself is gone).
    lost_ws: BTreeSet<String>,
    integration_ws: BTreeSet<String>,
    /// Task instance invocations per task, in entry order (proposal
    /// parallel-fanout §3.5): never the run's active invocation.
    instances: BTreeMap<String, Vec<Invocation>>,
    /// The latest `bundle.observed` is not `same` (#224, v2.10.10).
    bundle_bad: bool,
    bundle_unreadable: bool,
    /// The latest leader fact is `leader.unmeasured` (#111, v2.10.10).
    leader_unmeasured: bool,
    cached_graph: core::cell::OnceCell<Option<Expanded>>,
}

/// The keys `af policy override` may raise during a run (§6, 1a).
pub const OVERRIDE_KEYS: &[&str] = &[
    "provider_retry.max",
    "max_schema_errors",
    "render.max_tokens",
    "decisions.max_total",
];

impl State {
    /// The pinned policy, if the ledger pins it exactly once.
    pub fn policy(&self) -> Option<Policy> {
        match (self.policy_pins.as_slice(), self.bundle_pins.as_slice()) {
            ([limits], [bundle]) => Some(Policy {
                limits: limits.clone(),
                stacks: bundle.profile.stacks.clone(),
                verify_stacks: bundle.profile.policy.verify.stacks,
            }),
            _ => None,
        }
    }

    /// The pinned expanded graph: built-in when `definition` is absent, or validated
    /// from `bundle.pinned.graph.definition` (`afdesk/5`), matching `digest_expanded`.
    pub fn graph(&self) -> Option<Expanded> {
        self.cached_graph
            .get_or_init(|| self.compute_graph())
            .clone()
    }

    fn compute_graph(&self) -> Option<Expanded> {
        let [bundle] = self.bundle_pins.as_slice() else {
            return None;
        };
        let exp = match &bundle.graph.definition {
            None => {
                let g = graph::builtin(&bundle.graph.id, bundle.graph.version)?;
                graph::expand(&g)
            }
            Some(def) => {
                if !graph::check_custom_top_keys(def).is_empty() {
                    return None;
                }
                let g = graph::from_value(def).ok()?;
                if g.id != bundle.graph.id || g.version != bundle.graph.version {
                    return None;
                }
                let exp = graph::expand(&g);
                let limits = match self.policy_pins.as_slice() {
                    [limits] => Some(limits),
                    [] => None,
                    _ => return None,
                };
                if !graph::validate_custom(&exp, limits).is_empty() {
                    return None;
                }
                exp
            }
        };
        (exp.digest() == bundle.graph.digest_expanded).then_some(exp)
    }

    pub fn records(&self) -> &[Record] {
        &self.records
    }

    /// The active invocation (the last entered one).
    pub fn active(&self) -> Option<&Invocation> {
        self.invocations.last()
    }

    /// The invocation `id` (any, active or not).
    pub fn invocation(&self, id: &str) -> Option<&Invocation> {
        self.invocations.iter().find(|i| i.id == id)
    }

    /// The effective value of an overridable key: the latest effective
    /// `policy.override`, else the pin (`None`: the policy is off).
    pub fn effective(&self, key: &str, limits: &Limits) -> Option<u64> {
        if let Some(v) = self.overrides.get(key) {
            return Some(*v);
        }
        match key {
            "provider_retry.max" => Some(u64::from(limits.provider_retry.max)),
            "max_schema_errors" => limits.max_schema_errors.map(u64::from),
            "render.max_tokens" => limits.render.as_ref().map(|r| r.max_tokens),
            "decisions.max_total" => limits.decisions.map(|d| u64::from(d.max_total)),
            _ => None,
        }
    }

    /// Whether the record observes an attempt older than the task's latest
    /// reserved one (fencing, §4.2).
    fn superseded(&self, record: &Record) -> bool {
        match (&record.task, record.attempt) {
            (Some(task), Some(attempt)) => self
                .latest_attempt
                .get(task)
                .is_some_and(|latest| attempt < *latest),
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
        slot.person_seq = None;
        slot.category = None;
        slot.retry_after_s = None;
        slot.recovery = Recovery::Backoff;
    }

    fn active_id(&self) -> Option<String> {
        self.active().map(|i| i.id.clone())
    }

    /// The latest valid seq of each bound state fact type (§5 `inputs{}`).
    fn bound_inputs(&self) -> BTreeMap<String, Seq> {
        let mut out = BTreeMap::new();
        for r in &self.records {
            let kind = match &r.payload {
                Payload::SpecBaselined(_) => "spec.baselined",
                Payload::SpecDeltaConfirmed(_) => "spec.delta_confirmed",
                Payload::PlanValidated(_) => "plan.validated",
                _ => continue,
            };
            out.insert(kind.to_owned(), r.seq);
        }
        out
    }

    /// Fold one record.
    pub fn apply(&mut self, record: &Record) {
        match &record.payload {
            Payload::RunCreated(created) => {
                self.leader.pinned_security = created.security_digest.clone();
                self.ci_principal = created.principal == Some(crate::record::PrincipalKind::Ci);
            }
            Payload::LeaderObserved(observed) => {
                if self.leader.latest.is_none() {
                    self.leader.baseline_security = Some(observed.security_digest.clone());
                    self.leader.baseline_report = Some(observed.report_digest.clone());
                }
                if let Some((_, digest)) = self
                    .leader
                    .reports
                    .iter_mut()
                    .find(|(seq, _)| *seq == observed.observation_seq)
                {
                    *digest = observed.report_digest.clone();
                } else {
                    self.leader
                        .reports
                        .push((observed.observation_seq, observed.report_digest.clone()));
                }
                self.leader.latest = Some(observed.clone());
                self.leader_unmeasured = false;
            }
            Payload::LeaderUnmeasured(_) => self.leader_unmeasured = true,
            Payload::BundleObserved(observed) => {
                use crate::record::BundleState;
                self.bundle_bad =
                    matches!(observed.state, BundleState::Mismatch | BundleState::Missing);
                self.bundle_unreadable = observed.state == BundleState::Unreadable;
            }
            Payload::ApprovalRevisionCapAck(ack)
                if ack.authorized_by.kind != crate::record::PrincipalKind::Worker =>
            {
                self.revision_acks
                    .push((ack.revision_count, ack.delta_digest.clone()));
            }
            Payload::ApprovalLeaderDriftAck(ack)
                if ack.authorized_by.kind != crate::record::PrincipalKind::Worker =>
            {
                if self
                    .leader
                    .reports
                    .iter()
                    .find(|(seq, _)| *seq == ack.observation_seq)
                    .map(|(_, d)| d)
                    == Some(&ack.report_digest)
                {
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
            Payload::RunPaused(_) => self.paused = true,
            Payload::RunResumed(_) => self.paused = false,
            Payload::PolicyPinned(limits) => {
                self.policy_pins.push(limits.clone());
                self.cached_graph.take();
            }
            Payload::BundlePinned(bundle) => {
                self.bundle_pins.push(bundle.clone());
                self.cached_graph.take();
            }
            Payload::NodeEntered(entered) => {
                let inv = Invocation {
                    id: entered.invocation.clone(),
                    path: entered.path.clone(),
                    entered: record.seq,
                    inputs: entered.inputs.clone(),
                    via: None,
                };
                match graph::instance_path(&entered.path) {
                    Some((_, task, _)) => {
                        self.instances.entry(task.to_owned()).or_default().push(inv)
                    }
                    None => self.invocations.push(inv),
                }
            }
            Payload::EdgeTaken(edge) => {
                let inv = Invocation {
                    id: edge.to_invocation.clone(),
                    path: edge.to_path.clone(),
                    entered: record.seq,
                    inputs: edge.inputs.clone(),
                    via: Some(edge.class),
                };
                match graph::instance_path(&edge.to_path) {
                    Some((_, task, _)) => {
                        self.instances.entry(task.to_owned()).or_default().push(inv)
                    }
                    None => self.invocations.push(inv),
                }
            }
            Payload::ProviderError(error) => {
                if !error.category.consumes_attempt() && !self.superseded(record) {
                    // Opt-in collection can retain an error after its job
                    // was superseded. Bind it only to a prior explicit call
                    // owner, never to the later invocation or a model label.
                    let owner = self
                        .policy()
                        .filter(|p| p.limits.controller_budget.is_some())
                        .and_then(|_| {
                            self.records.iter().find_map(|prior| {
                                let Payload::CostCall(call) = &prior.payload else {
                                    return None;
                                };
                                let attempt = call.attempt.or(prior.attempt);
                                if call.call_id != error.call_id
                                    || success_slot_kind(call.kind) != error.kind
                                    || call.attempt.zip(prior.attempt).is_some_and(|(a, b)| a != b)
                                    || prior
                                        .task
                                        .as_ref()
                                        .zip(record.task.as_ref())
                                        .is_some_and(|(a, b)| a != b)
                                    || attempt.zip(record.attempt).is_some_and(|(a, b)| a != b)
                                {
                                    return None;
                                }
                                Some((
                                    Some(call.node_invocation.clone()?),
                                    prior.task.clone().or_else(|| record.task.clone()),
                                    attempt.or(record.attempt),
                                ))
                            })
                        });
                    let (invocation, task, attempt) = owner
                        .unwrap_or_else(|| (self.active_id(), record.task.clone(), record.attempt));
                    let key = (invocation, error.kind, task);
                    let slot = self.slots.entry(key).or_default();
                    slot.errors = slot.errors.saturating_add(1);
                    slot.last_seq = record.seq;
                    slot.last_attempt = attempt;
                    slot.category = Some(error.category);
                    slot.retry_after_s = error.retry_after_s;
                    let next_recovery = Recovery::of(error);
                    if matches!(next_recovery, Recovery::Person(_))
                        && !matches!(slot.recovery, Recovery::Person(_))
                    {
                        slot.person_seq = Some(record.seq);
                    }
                    slot.recovery = slot.recovery.after(next_recovery);
                    slot.error_calls.insert(error.call_id.clone());
                }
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
                    let invocation = call.node_invocation.clone().or_else(|| self.active_id());
                    self.succeed(Success {
                        kind: success_slot_kind(call.kind),
                        invocation,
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
                let invocation = self.active_id();
                self.succeed(Success {
                    kind: ProviderKind::Worker,
                    invocation,
                    task: record.task.clone(),
                    call_id: None,
                    attempt: record.attempt,
                });
            }
            Payload::PolicyOverride(over)
                if over.effective && OVERRIDE_KEYS.contains(&over.key.as_str()) =>
            {
                if let Some(value) = over.value.as_u64() {
                    if over.key == "provider_retry.max" {
                        for slot in self.slots.values_mut() {
                            slot.recovery = Recovery::Backoff;
                            slot.person_seq = None;
                        }
                    }
                    self.overrides.insert(over.key.clone(), value);
                }
            }
            Payload::AttemptReserved(reserved) => {
                let latest = self
                    .latest_attempt
                    .entry(reserved.task.clone())
                    .or_insert(0);
                *latest = (*latest).max(reserved.attempt);
            }
            _ => {}
        }
        self.records.push(record.clone());
    }

    // --- the Decision ---------------------------------------------------------------------

    /// The Decision for the folded prefix.
    fn blocking_provider_slot(&self, exp: &crate::graph::Expanded) -> Option<&Slot> {
        let fans_out = exp.graph.nodes.iter().any(|n| n.kind == Kind::FanOut);
        let active = self.active_id();
        self.slots
            .iter()
            .filter(|((invocation, kind, task), s)| {
                *invocation == active
                    && s.errors > 0
                    && !(fans_out
                        && *kind == ProviderKind::Worker
                        && task
                            .as_ref()
                            .is_some_and(|t| self.instances.contains_key(t)))
            })
            .map(|(_, s)| s)
            .max_by_key(|s| s.last_seq)
    }

    pub fn provider_block_error_seq(&self) -> Option<Seq> {
        let exp = self.graph()?;
        let slot = self.blocking_provider_slot(&exp)?;
        match slot.recovery {
            Recovery::Person(_) => slot.person_seq.or(Some(slot.last_seq)),
            Recovery::Backoff => Some(slot.last_seq),
        }
    }

    pub fn decide(&self) -> Decision {
        self.next_step().decision
    }

    /// The Decision and the effect `continue` performs for it.
    pub fn next_step(&self) -> Next {
        match self.terminal {
            Some(Terminal::Done) => return Next::just(Decision::Done),
            Some(Terminal::Aborted) => {
                return Next::just(Decision::Wait {
                    on: WaitOn::RunAborted,
                });
            }
            None => {}
        }
        if self.paused {
            return Next::just(Decision::Pause);
        }
        let (Some(policy), Some(exp)) = (self.policy(), self.graph()) else {
            return Next::just(Decision::Blocked(Blocked::BundleInvalid));
        };
        if self.bundle_bad {
            return Next::just(Decision::Blocked(Blocked::BundleInvalid));
        }
        if self.bundle_unreadable {
            return Next::just(Decision::Blocked(Blocked::Io));
        }
        if !self.lost_ws.is_empty() {
            return Next::just(Decision::Blocked(Blocked::ClaimMissing));
        }
        if self.leader_unmeasured {
            return Next::just(Decision::Blocked(Blocked::DriftUnmeasured));
        }
        if let Some(blocked) = self.leader.blocked() {
            return Next::just(Decision::Blocked(blocked));
        }
        // A missing stop acknowledgement is Unknown, never implicit exit.
        // Only controller collection/application can release this generation.
        // A graph with a `fan_out` judges each generation in its instance
        // (proposal parallel-fanout §3.7): one unresolved generation blocks
        // new spawns there, never another branch's collection.
        let fans_out = exp.graph.nodes.iter().any(|n| n.kind == Kind::FanOut);
        if !fans_out
            && self
                .records
                .iter()
                .any(|r| is_unretired_managed_allocation(&self.records, r))
            && !self
                .records
                .iter()
                .any(|r| matches!(r.payload, Payload::ManagedApplied(_)))
        {
            return Next::just(Decision::Blocked(Blocked::UnknownUnresolved));
        }
        if let Some(slot) = self.blocking_provider_slot(&exp) {
            // A provider retry is another admitted launch, not a bypass
            // around the immutable allowance. Keep its block replayable.
            if let Some(inv) = self.active()
                && let Some(node) = exp.node(&inv.path)
                && node.kind == Kind::Review
                && !crate::budget::pending_review(&self.records, &inv.id)
                && let Err(blocked) = crate::budget::admission(
                    &self.records,
                    policy.limits.controller_budget.as_ref(),
                    node.param_u64("min_approvals").unwrap_or(2).max(2),
                )
            {
                return Next::just(Decision::Blocked(blocked));
            }
            if let Recovery::Person(category) = slot.recovery {
                return Next::just(Decision::Blocked(Blocked::ProviderUnavailable {
                    category,
                    retry_after: None,
                    exhausted: true,
                }));
            }
            let retry = &policy.limits.provider_retry;
            let max = self
                .effective("provider_retry.max", &policy.limits)
                .unwrap_or(u64::from(retry.max));
            let index = (slot.errors as usize - 1).min(retry.backoff_s.len().saturating_sub(1));
            let backoff = retry.backoff_s.get(index).copied();
            return Next::just(Decision::Blocked(Blocked::ProviderUnavailable {
                category: slot.category.unwrap_or(ProviderCategory::Unknown),
                retry_after: slot.retry_after_s.or(backoff),
                exhausted: u64::from(slot.errors) > max,
            }));
        }
        let entry = Invocation {
            id: String::new(),
            path: exp.graph.entry.clone(),
            entered: 0,
            inputs: BTreeMap::new(),
            via: None,
        };
        let inv = self.active().cloned().unwrap_or(entry);
        let Some(node) = exp.node(&inv.path).cloned() else {
            return Next::just(Decision::Blocked(Blocked::BundleInvalid));
        };
        let fuel = policy
            .limits
            .max_node_invocations
            .map_or_else(|| exp.fuel_bound(&policy.limits), u64::from);
        if self.count() as u64 > fuel {
            return Next::just(Decision::Blocked(Blocked::GraphFuel));
        }
        // Handler priority stale > block > wait > emit (R11 §5.1): a run-scope
        // invocation whose consumed state fact was replaced re-enters first.
        if node.scope == graph::Scope::Run
            && let Some((key, facts)) = self.stale(&exp, &inv, &node)
        {
            return self.revise(&exp, &policy, &inv, &node, key, facts, fuel);
        }
        let pending = crate::specdelta::pending(&self.records).is_some();
        // A graph with a fan_out widens the R11 §5.2 hold to every new start
        // (proposal parallel-fanout §10.3 decision 2): while a delta waits for
        // the user, no job (task or run verify, review, launch), no rework
        // edge, no new attempt and no controller integration step starts —
        // workers already running go on. Only a block of its own (a cap, a
        // moved integration workspace, …) is still reported as one.
        let fan_pending = pending && exp.graph.nodes.iter().any(|n| n.kind == Kind::FanOut);
        let withheld = || {
            if self.ci_principal {
                Next::just(Decision::Blocked(Blocked::ApprovalUnavailable))
            } else {
                Next::just(Decision::Wait {
                    on: WaitOn::SpecDeltaPending,
                })
            }
        };
        // §35 5: the decision channel is on only where the run pins it.
        let decisions_on = policy.limits.decisions.is_some();
        if decisions_on
            && let Some(max) = self.effective("decisions.max_total", &policy.limits)
            && crate::decisions::blocking_total(&self.records) as u64 > max
        {
            return Next::just(Decision::Blocked(Blocked::DecisionCap));
        }
        let deciding = decisions_on && !crate::decisions::open_blocking(&self.records).is_empty();
        let undecided = || {
            if self.ci_principal {
                Next::just(Decision::Blocked(Blocked::ApprovalUnavailable))
            } else {
                Next::just(Decision::Wait {
                    on: WaitOn::UserDecisionPending,
                })
            }
        };
        match self.handle(&exp, &policy, &inv, &node) {
            // The plan node asks for no plan while a delta is pending: its
            // `plan.validated` is withheld too (R11 §5.2; `af plan submit`
            // refuses it).
            Step::Need(..) if node.kind == Kind::Plan && pending => withheld(),
            // §35 5 (review M3): the same for an open blocking decision.
            Step::Need(..) if node.kind == Kind::Plan && deciding => undecided(),
            Step::Wait(WaitOn::HandoffPending | WaitOn::SkillReadPending) if pending => withheld(),
            Step::Wait(WaitOn::HandoffPending | WaitOn::SkillReadPending) if deciding => {
                undecided()
            }
            Step::Need(..) | Step::Wait(_) if fan_pending => withheld(),
            // Waiting for running workers or for the confirmation itself is
            // the pending wait (F9: never an abort-only cap while it lasts).
            Step::Block(Blocked::UnknownUnresolved | Blocked::DoneUnmet { .. }) if fan_pending => {
                withheld()
            }
            Step::Emit { key, .. }
                if fan_pending && exp.edge(&node.name, key).is_none_or(|e| e.to != BLOCKED) =>
            {
                withheld()
            }
            Step::Need(decision, effect) => Next { decision, effect },
            Step::Block(blocked) => Next::just(Decision::Blocked(blocked)),
            Step::Wait(on) => Next::just(Decision::Wait { on }),
            // A pending spec delta withholds the run-scope forward edges
            // (R11 §5.2: `wait`, or `approval_unavailable` for a CI run).
            Step::Emit { key, .. }
                if node.scope == graph::Scope::Run
                    && exp
                        .edge(&node.name, key)
                        .is_some_and(|e| e.class == Class::Forward && e.to != BLOCKED)
                    && pending =>
            {
                withheld()
            }
            // §35 5: an open blocking decision withholds them the same way.
            Step::Emit { key, .. }
                if node.scope == graph::Scope::Run
                    && exp
                        .edge(&node.name, key)
                        .is_some_and(|e| e.class == Class::Forward && e.to != BLOCKED)
                    && deciding =>
            {
                undecided()
            }
            Step::Emit {
                key,
                facts,
                adopted,
                spec_checked,
            } => self.take(
                &exp,
                &policy,
                &inv,
                &node,
                key,
                facts,
                adopted,
                spec_checked,
                fuel,
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn take(
        &self,
        exp: &Expanded,
        policy: &Policy,
        inv: &Invocation,
        node: &graph::Node,
        key: &str,
        facts: Vec<Seq>,
        adopted: Vec<(Seq, String)>,
        spec_checked: Option<(SpecCheckResult, Vec<String>)>,
        fuel: u64,
    ) -> Next {
        let synthetic;
        let edge = if (node.kind == Kind::Done || node.kind == Kind::Review) && key == "stale" {
            let to = if node.disposition() == graph::Disposition::Report {
                self.invocations
                    .iter()
                    .rev()
                    .find(|i| exp.node(&i.path).is_some_and(|n| n.kind == Kind::Findings))
                    .map(|i| i.path.clone())
            } else if node.kind == Kind::Review {
                exp.fresh_reentry_node_for(&node.name)
            } else {
                exp.fresh_reentry_node()
            };
            let Some(to) = to else {
                return Next::just(Decision::Blocked(Blocked::BundleInvalid));
            };
            let collector = if node.kind == Kind::Review {
                None
            } else {
                exp.edges
                    .iter()
                    .find(|e| e.from == to && e.class == Class::Rework)
                    .and_then(|e| e.collector.clone())
            };
            synthetic = graph::ExpandedEdge {
                from: node.name.clone(),
                key: key.to_owned(),
                to,
                class: Class::Rework,
                collector,
                generated: true,
            };
            &synthetic
        } else {
            let Some(edge) = exp.edge(&node.name, key) else {
                return Next::just(Decision::Blocked(Blocked::BundleInvalid));
            };
            edge
        };
        if edge.to == BLOCKED {
            return Next::just(Decision::Blocked(Blocked::GraphDeclared {
                node: node.name.clone(),
                key: key.to_owned(),
            }));
        }
        let mut round = None;
        if edge.class == Class::Rework
            && let Some(collector) = &edge.collector
        {
            let taken = self
                .records
                .iter()
                .filter(|r| match &r.payload {
                    Payload::EdgeTaken(e) => {
                        e.class == crate::record::EdgeClass::Rework
                            && e.collector.as_deref() == Some(collector.as_str())
                    }
                    _ => false,
                })
                .count() as u64;
            let max = exp
                .node(collector)
                .and_then(|c| c.rounds_max.as_ref())
                .and_then(|r| r.resolve(&policy.limits))
                .unwrap_or(0);
            if taken + 1 > max {
                return Next::just(Decision::Blocked(match node.kind {
                    Kind::Review => Blocked::ReviewCap,
                    Kind::SpecCheck => Blocked::PlanRevsExhausted,
                    // A red integrated tree past the round cap (`verify_run.fail
                    // → plan`, proposal orchestrate-mode §3·§5): no round left.
                    Kind::Verify if exp.node(collector).is_some_and(|c| c.kind == Kind::Plan) => {
                        Blocked::PlanRevsExhausted
                    }
                    _ => Blocked::ReworkCap,
                }));
            }
            round = Some(taken + 1);
        }
        if self.count() as u64 + 1 > fuel {
            return Next::just(Decision::Blocked(Blocked::GraphFuel));
        }
        let plan = EdgePlan {
            from_invocation: inv.id.clone(),
            from_path: node.name.clone(),
            key: key.to_owned(),
            facts,
            to_path: edge.to.clone(),
            to_invocation: format!("i{}", self.count() + 1),
            class: edge.class,
            collector: edge.collector.clone(),
            round,
            revision: None,
            inputs: self.edge_inputs(exp, inv, &edge.to),
            task: None,
        };
        Next {
            decision: Decision::Advance {
                node: node.name.clone(),
                key: key.to_owned(),
                to: edge.to.clone(),
            },
            effect: Effect::Edge {
                edge: plan,
                spec_checked,
                adopted,
                evidenced: None,
            },
        }
    }

    // --- staleness and revision (R11 §5.1, §10.2) ------------------------------------------

    /// The seq of the latest `kind` fact the invocation bound: its `inputs`,
    /// else the latest one before it entered (`node.entered` binds none).
    fn bound_of(&self, inv: &Invocation, kind: &str) -> Seq {
        if let Some(seq) = inv.inputs.get(kind) {
            return *seq;
        }
        self.records
            .iter()
            .filter(|r| r.seq < inv.entered && r.kind == kind)
            .map(|r| r.seq)
            .max()
            .unwrap_or(0)
    }

    /// The spec fact the invocation bound (either spec state fact type).
    fn bound_spec(&self, inv: &Invocation) -> Seq {
        let bound = [
            inv.inputs.get("spec.baselined"),
            inv.inputs.get("spec.delta_confirmed"),
        ]
        .into_iter()
        .flatten()
        .copied()
        .max();
        bound.unwrap_or_else(|| {
            self.bound_of(inv, "spec.baselined")
                .max(self.bound_of(inv, "spec.delta_confirmed"))
        })
    }

    /// `stale(spec)` / `stale(plan)` of a run-scope invocation: a newer
    /// valid state fact of a type its kind consumes (not one it produces)
    /// than the one it bound — `(key, trigger seqs)`; spec wins.
    fn stale(
        &self,
        exp: &Expanded,
        inv: &Invocation,
        node: &graph::Node,
    ) -> Option<(&'static str, Vec<Seq>)> {
        if inv.id.is_empty() {
            return None;
        }
        if node.kind != Kind::Spec && exp.edge(&node.name, graph::STALE_SPEC).is_some() {
            let bound = self.bound_spec(inv);
            let newer: Vec<Seq> = self
                .records
                .iter()
                .filter(|r| r.seq > bound && matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
                .map(|r| r.seq)
                .collect();
            if !newer.is_empty() {
                return Some((graph::STALE_SPEC, newer));
            }
        }
        if !matches!(node.kind, Kind::Spec | Kind::Plan)
            && exp.edge(&node.name, graph::STALE_PLAN).is_some()
        {
            let bound = self.bound_of(inv, "plan.validated");
            let newer: Vec<Seq> = self
                .records
                .iter()
                .filter(|r| r.seq > bound && matches!(r.payload, Payload::PlanValidated(_)))
                .map(|r| r.seq)
                .collect();
            if !newer.is_empty() {
                return Some((graph::STALE_PLAN, newer));
            }
        }
        None
    }

    /// The revision edges the run took.
    pub fn revisions(&self) -> u64 {
        self.records
            .iter()
            .filter(|r| {
                matches!(&r.payload, Payload::EdgeTaken(e)
                    if e.class == crate::record::EdgeClass::Revision)
            })
            .count() as u64
    }

    /// The acks that raised the revision cap: one per distinct revision
    /// count at or past `max_revisions`, at most `max_revision_acks`.
    fn revision_acks_used(&self, limits: &Limits) -> u64 {
        let mut counts: Vec<u64> = self.revision_acks.iter().map(|(c, _)| *c).collect();
        crate::sort::ord(&mut counts);
        counts.dedup();
        let max = u64::from(limits.max_revisions);
        (counts.iter().filter(|c| **c >= max).count() as u64)
            .min(u64::from(limits.max_revision_acks))
    }

    /// The digest an ack of the current cap is bound to: the latest
    /// confirmed delta (`""` when the run has none — a plan revision).
    pub fn revision_digest(&self) -> String {
        self.records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::SpecDeltaConfirmed(d) => Some(d.delta_digest.clone()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// `(revision count, delta digest)` an ack approves now: the run is
    /// `blocked(revision_cap)` and `max_revision_acks` are left (§10.2).
    pub fn revision_ack_due(&self) -> Option<(u64, String)> {
        if self.decide() != Decision::Blocked(Blocked::RevisionCap) {
            return None;
        }
        let policy = self.policy()?;
        let used = self.revision_acks_used(&policy.limits);
        (used < u64::from(policy.limits.max_revision_acks))
            .then(|| (self.revisions(), self.revision_digest()))
    }

    #[allow(clippy::too_many_arguments)]
    fn revise(
        &self,
        exp: &Expanded,
        policy: &Policy,
        inv: &Invocation,
        node: &graph::Node,
        key: &'static str,
        facts: Vec<Seq>,
        fuel: u64,
    ) -> Next {
        let Some(edge) = exp.edge(&node.name, key) else {
            return Next::just(Decision::Blocked(Blocked::BundleInvalid));
        };
        let taken = self.revisions();
        let cap = u64::from(policy.limits.max_revisions) + self.revision_acks_used(&policy.limits);
        if taken + 1 > cap {
            return Next::just(Decision::Blocked(Blocked::RevisionCap));
        }
        if self.count() as u64 + 1 > fuel {
            return Next::just(Decision::Blocked(Blocked::GraphFuel));
        }
        let plan = EdgePlan {
            from_invocation: inv.id.clone(),
            from_path: node.name.clone(),
            key: key.to_owned(),
            facts,
            to_path: edge.to.clone(),
            to_invocation: format!("i{}", self.count() + 1),
            class: Class::Revision,
            collector: None,
            round: None,
            revision: Some(taken + 1),
            inputs: self.edge_inputs(exp, inv, &edge.to),
            task: None,
        };
        Next {
            decision: Decision::Advance {
                node: node.name.clone(),
                key: key.to_owned(),
                to: edge.to.clone(),
            },
            effect: Effect::Edge {
                edge: plan,
                spec_checked: None,
                adopted: Vec::new(),
                evidenced: None,
            },
        }
    }

    /// The `inputs` of an edge into `to`: the latest valid seq of each state
    /// fact type, except a type the target produces, which stays what the
    /// from invocation bound — the target derives its own output again (a
    /// re-entered plan consumes a plan submitted after that, J M8).
    fn edge_inputs(&self, exp: &Expanded, from: &Invocation, to: &str) -> BTreeMap<String, Seq> {
        let mut inputs = self.bound_inputs();
        if let Some(target) = exp.node(to) {
            for kind in target.kind.produces() {
                if inputs.contains_key(*kind) {
                    match self.bound_of(from, kind) {
                        0 => inputs.remove(*kind),
                        seq => inputs.insert((*kind).to_owned(), seq),
                    };
                }
            }
        }
        inputs
    }

    // --- handlers ---------------------------------------------------------------------------

    fn handle(
        &self,
        exp: &Expanded,
        policy: &Policy,
        inv: &Invocation,
        node: &graph::Node,
    ) -> Step {
        match node.kind {
            Kind::Spec => self.spec_step(inv),
            Kind::Plan => self.plan_step(policy, inv),
            Kind::AgentStep => self.agent_step(exp, policy, inv),
            Kind::Verify => self.verify_step(policy, inv),
            Kind::Review => self.review_step(policy, inv, node),
            Kind::SpecCheck => self.spec_check_step(),
            Kind::Done if node.disposition() == graph::Disposition::Report => {
                self.done_report_step(policy, inv)
            }
            Kind::Done => self.done_step(policy, inv),
            Kind::TestFirst => self.test_first_step(inv),
            Kind::Contract => self.contract_step(inv),
            Kind::Findings => self.findings_step(inv),
            // Report-graph approval (V11·V12 keep it to `disposition: report` graphs).
            Kind::Approval => self.approval_step(exp, inv, node),
            // `parallel@1` (V12·V19 keep these to the kit graph).
            Kind::FanOut => self.fan_out_step(exp, policy, inv, node),
            Kind::Integrate => self.integrate_step(policy, inv),
            // No stage-1 handler (V12·V19 keep these out of a stage-1 bundle).
            _ => Step::Wait(WaitOn::NoHandler),
        }
    }

    /// `test_first` (§9, v2.10.14): the controller's `evidence.test_first`
    /// bound to this invocation and the latest tree decides `green` (RED
    /// recorded for `new`, GREEN at the latest sha) or `missing`; without
    /// one there is no step yet: `continue` runs the controller RED/GREEN
    /// probe ([`State::test_first_job`]) and records one.
    fn test_first_step(&self, inv: &Invocation) -> Step {
        let sha = self.latest_tree().map(|(_, s)| s);
        let found = self.window(inv).rev().find_map(|r| match &r.payload {
            Payload::EvidenceTestFirst(e) if e.node_invocation == inv.id => Some((r.seq, e)),
            _ => None,
        });
        match found {
            None => Step::Wait(WaitOn::NoHandler),
            Some((seq, e)) => {
                let bound = sha.as_deref() == Some(e.green.sha.as_str())
                    && (e.kind == crate::record::TestFirstKind::Repair || e.red.is_some());
                Step::Emit {
                    key: if bound { "green" } else { "missing" },
                    facts: vec![seq],
                    adopted: if bound {
                        vec![(seq, e.green.sha.clone())]
                    } else {
                        Vec::new()
                    },
                    spec_checked: None,
                }
            }
        }
    }

    /// `contract` (proposal `refactor-contract-graph.md` §3.2): the
    /// controller's `evidence.contract` bound to this invocation decides
    /// `held` (no broken condition, probed at the latest tree's sha) or
    /// `broken`; without one there is no step yet: `continue` runs the
    /// controller contract probe ([`State::contract_job`]) and records one.
    fn contract_step(&self, inv: &Invocation) -> Step {
        let sha = self.latest_tree().map(|(_, s)| s);
        let found = self.window(inv).rev().find_map(|r| match &r.payload {
            Payload::EvidenceContract(e) if e.node_invocation == inv.id => Some((r.seq, e)),
            _ => None,
        });
        match found {
            None => Step::Wait(WaitOn::NoHandler),
            Some((seq, e)) => {
                let held = e.broken.is_empty() && sha.as_deref() == Some(e.head.sha.as_str());
                // A red base is no starting point for a contract: work cannot
                // make it hold, so the run stops for the user (`@blocked`)
                // instead of spending rework rounds (decision 2026-11-10).
                let base_red = e
                    .broken
                    .contains(&crate::record::ContractBroken::BaseNotGreen);
                Step::Emit {
                    key: if held {
                        "held"
                    } else if base_red {
                        "base_red"
                    } else {
                        "broken"
                    },
                    facts: vec![seq],
                    adopted: if held {
                        vec![(seq, e.head.sha.clone())]
                    } else {
                        Vec::new()
                    },
                    spec_checked: None,
                }
            }
        }
    }

    /// `findings` (proposal `figure-out-graph.md` §3.1): the controller's
    /// `evidence.findings` bound to this invocation decides `bound` (no
    /// unbound code, judged at the latest tree's sha) or `unbound`; without
    /// one there is no step yet: `continue` runs the controller findings
    /// probe ([`State::findings_job`]) and records one.
    fn findings_step(&self, inv: &Invocation) -> Step {
        let sha = self.latest_tree().map(|(_, s)| s);
        let found = self.window(inv).rev().find_map(|r| match &r.payload {
            Payload::EvidenceFindings(e) if e.node_invocation == inv.id => Some((r.seq, e)),
            _ => None,
        });
        match found {
            None => Step::Wait(WaitOn::NoHandler),
            Some((seq, e)) => {
                let bound = e.unbound.is_empty()
                    && e.sha256.is_some()
                    && sha.as_deref() == Some(e.sha.as_str());
                Step::Emit {
                    key: if bound { "bound" } else { "unbound" },
                    facts: vec![seq],
                    adopted: if bound {
                        vec![(seq, e.sha.clone())]
                    } else {
                        Vec::new()
                    },
                    spec_checked: None,
                }
            }
        }
    }

    /// The report the active `approval` invocation shows: the bound
    /// `evidence.findings` its entering edge names (`None`: entered without
    /// one, or the display is not a findings node — no approval is due).
    fn approval_display(
        &self,
        exp: &Expanded,
        inv: &Invocation,
        node: &graph::Node,
    ) -> Option<ApprovalDue> {
        let display = exp.node(node.param_str("display")?)?;
        if display.kind != Kind::Findings {
            return None;
        }
        let facts = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EdgeTaken(e) if e.to_invocation == inv.id && r.seq == inv.entered => {
                Some(e.facts.clone())
            }
            _ => None,
        })?;
        self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceFindings(f)
                if facts.contains(&r.seq) && f.unbound.is_empty() && r.seq < inv.entered =>
            {
                Some(ApprovalDue {
                    invocation: inv.id.clone(),
                    node: node.name.clone(),
                    findings_seq: r.seq,
                    sha: f.sha.clone(),
                    blob_oid: f.blob_oid.clone(),
                    bytes: f.bytes,
                    sha256: f.sha256.clone()?,
                })
            }
            _ => None,
        })
    }

    /// `approval` (proposal `figure-out-graph.md` §3.4): a person's
    /// `approval.findings` recorded in this invocation for exactly the
    /// displayed report decides `approve` or `reject`; a CI run has nobody
    /// to ask (`ci: block` → `approval_unavailable`); otherwise the run
    /// waits for the user (no timeout).
    fn approval_step(&self, exp: &Expanded, inv: &Invocation, node: &graph::Node) -> Step {
        let Some(due) = self.approval_display(exp, inv, node) else {
            return Step::Wait(WaitOn::NoHandler);
        };
        if self.ci_principal {
            return Step::Block(Blocked::ApprovalUnavailable);
        }
        let decided = self.window(inv).rev().find_map(|r| match &r.payload {
            Payload::ApprovalFindings(a)
                if a.node_invocation == inv.id
                    && a.display_sha256 == due.sha256
                    && a.authorized_by.kind != crate::record::PrincipalKind::Worker =>
            {
                Some((r.seq, a.decision))
            }
            _ => None,
        });
        match decided {
            None => Step::Wait(WaitOn::UserDecisionPending),
            Some((seq, decision)) => Step::Emit {
                key: match decision {
                    crate::record::ApproveOrReject::Approve => "approve",
                    crate::record::ApproveOrReject::Reject => "reject",
                },
                facts: vec![seq],
                adopted: Vec::new(),
                spec_checked: None,
            },
        }
    }

    fn window<'a>(&'a self, inv: &Invocation) -> impl DoubleEndedIterator<Item = &'a Record> + 'a {
        let entered = inv.entered;
        self.records.iter().filter(move |r| r.seq > entered)
    }

    /// `render` for this invocation, unless its recorded render overflows
    /// the token budget (§8.3 R14: never truncated — `render_overflow`).
    fn render_step(
        &self,
        policy: &Policy,
        inv: &Invocation,
        attempt: Option<(String, u64)>,
    ) -> Step {
        if let Some(max) = self.effective("render.max_tokens", &policy.limits) {
            let emitted = self.window(inv).rev().find_map(|r| match &r.payload {
                Payload::RenderEmitted(e)
                    if e.invocation == inv.id && e.attempt == attempt.as_ref().map(|a| a.1) =>
                {
                    Some(e)
                }
                _ => None,
            });
            if let Some(e) = emitted
                && e.est_tokens > max
            {
                let mut sections: Vec<(u64, &str)> =
                    vec![(e.prefix_bytes, "prefix"), (e.suffix_bytes, "suffix")];
                sections.retain(|(b, _)| *b > 0);
                crate::sort::by_key(&mut sections, |s| core::cmp::Reverse(s.0));
                return Step::Block(Blocked::RenderOverflow {
                    sections: sections.into_iter().map(|(_, s)| s.to_owned()).collect(),
                    est_tokens: e.est_tokens,
                    max,
                });
            }
        }
        Step::Need(
            Decision::Render,
            Effect::Render {
                invocation: inv.id.clone(),
                path: inv.path.clone(),
                attempt,
            },
        )
    }

    /// The session's current attempt `(task, n)`: the latest reserved
    /// attempt of the session's task ([`session_reserved`]).
    fn session_attempt(&self) -> Option<(String, u64)> {
        session_reserved(&self.records).map(|a| (a.task.clone(), a.attempt))
    }

    fn spec_step(&self, inv: &Invocation) -> Step {
        // Re-entered by a revision: baseline the confirmed rev once (§5.1).
        if inv.via == Some(crate::record::EdgeClass::Revision)
            && !self
                .window(inv)
                .any(|r| matches!(r.payload, Payload::SpecBaselined(_)))
            && let Some((rev, items)) = spec_latest(&self.records)
            && let Some((from, digest)) = self.records.iter().rev().find_map(|r| match &r.payload {
                Payload::SpecDeltaConfirmed(d) if d.rev == rev => {
                    Some((r.seq, d.artifact_digest.clone()))
                }
                _ => None,
            })
        {
            let artifact_path = self
                .records
                .iter()
                .find_map(|r| match &r.payload {
                    Payload::SpecBaselined(b) => Some(b.artifact_path.clone()),
                    _ => None,
                })
                .unwrap_or_else(|| ".agent-flow/spec.md".to_owned());
            return Step::Need(
                Decision::Advance {
                    node: inv.path.clone(),
                    key: "baselined".to_owned(),
                    to: String::new(),
                },
                Effect::Baseline {
                    rev,
                    from,
                    artifact_path,
                    artifact_digest: digest,
                    items,
                },
            );
        }
        if let Some(step) = self.spec_commit_step(inv) {
            return step;
        }
        match latest_seq(&self.records, |p| matches!(p, Payload::SpecBaselined(_))) {
            Some(seq) => Step::Emit {
                key: "baselined",
                facts: vec![seq],
                adopted: Vec::new(),
                spec_checked: None,
            },
            // No baseline: the session is shown the spec node (a run started
            // without `--spec` has no other baseline path in 1a).
            None => Step::Need(
                Decision::Render,
                Effect::Render {
                    invocation: inv.id.clone(),
                    path: inv.path.clone(),
                    attempt: self.session_attempt(),
                },
            ),
        }
    }

    /// Whether a `fan_out` invocation was entered before `before`: from then on
    /// the integration workspace is the controller's (proposal parallel-fanout
    /// §3.7, §10.1).
    fn fanned_out_before(&self, before: Seq) -> bool {
        let Some(exp) = self.graph() else {
            return false;
        };
        self.invocations.iter().any(|i| {
            i.entered < before && exp.node(&i.path).is_some_and(|n| n.kind == Kind::FanOut)
        })
    }

    /// A SPEC rev confirmed once the integration branch is the controller's
    /// reaches it as the controller's own commit (proposal parallel-fanout
    /// §10.3 decision 4): the spec node a revision re-entered records it
    /// (`integration.merged` without a task, ledger first, then the CAS ref
    /// move) and emits only once the workspace is observed at it. A
    /// confirmation recorded after that commit asks for another. `None`: no
    /// such commit is due (no fan_out graph, no revision, or before the first
    /// fan_out — the host session still commits the SPEC itself).
    fn spec_commit_step(&self, inv: &Invocation) -> Option<Step> {
        if inv.via != Some(crate::record::EdgeClass::Revision)
            || !self.fanned_out_before(inv.entered)
        {
            return None;
        }
        if let Some(moved) = self.int_moved(true) {
            return Some(Step::Block(moved));
        }
        let committed = self
            .window(inv)
            .rev()
            .find(|r| r.task.is_none() && matches!(r.payload, Payload::IntegrationMerged(_)))
            .map(|r| r.seq);
        let confirmed = latest_seq(&self.records, |p| {
            matches!(p, Payload::SpecDeltaConfirmed(_))
        });
        let chain = self.int_chain();
        let observed = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some((r.seq, t.sha.clone(), t.clean)),
            _ => None,
        });
        let at_head = committed.is_some_and(|c| {
            observed.is_some_and(|(seq, sha, clean)| clean && c < seq && chain.last() == Some(&sha))
        });
        let due = committed.is_none_or(|c| confirmed.is_some_and(|d| d > c));
        (due || !at_head).then_some(Step::Need(Decision::Merge, Effect::None))
    }

    /// The SPEC commit `continue` carries out now (decision 4): the active
    /// spec invocation needs it and nothing blocks or withholds it. `Some(
    /// (recorded, chain))`: the commit this invocation recorded and not yet
    /// superseded by a later confirmation (`None`: one is to be made), and the
    /// integration heads the ledger records.
    pub fn spec_commit_job(&self) -> Option<(Option<String>, Vec<String>)> {
        let exp = self.graph()?;
        let inv = self.active()?;
        if exp.node(&inv.path)?.kind != Kind::Spec || self.next_step().decision != Decision::Merge {
            return None;
        }
        let confirmed = latest_seq(&self.records, |p| {
            matches!(p, Payload::SpecDeltaConfirmed(_))
        });
        let recorded = self.window(inv).rev().find_map(|r| match &r.payload {
            Payload::IntegrationMerged(m)
                if r.task.is_none() && confirmed.is_none_or(|d| d < r.seq) =>
            {
                Some(m.sha.clone())
            }
            _ => None,
        });
        Some((recorded, self.int_chain()))
    }

    /// The spec rev the invocation is bound to (its `inputs`, else the
    /// latest baseline before it entered, else the latest).
    fn bound_spec_rev(&self, inv: &Invocation) -> Option<u64> {
        let rev_at = |seq: Seq| {
            self.records
                .iter()
                .find(|r| r.seq == seq)
                .and_then(|r| match &r.payload {
                    Payload::SpecBaselined(b) => Some(b.rev),
                    Payload::SpecDeltaConfirmed(d) => Some(d.rev),
                    _ => None,
                })
        };
        let bound = [
            inv.inputs.get("spec.delta_confirmed"),
            inv.inputs.get("spec.baselined"),
        ]
        .into_iter()
        .flatten()
        .filter_map(|s| rev_at(*s))
        .max();
        bound.or_else(|| spec_latest(&self.records).map(|(rev, _)| rev))
    }

    fn plan_step(&self, policy: &Policy, inv: &Invocation) -> Step {
        let spec_rev = self.bound_spec_rev(inv);
        // The plan the invocation is bound to: its `inputs`, else the latest
        // validated plan before it entered.
        let bound_plan = self.bound_of(inv, "plan.validated");
        let validated = self
            .records
            .iter()
            .filter(|r| r.seq > bound_plan)
            .filter_map(|r| match &r.payload {
                Payload::PlanValidated(p) if Some(p.spec_rev) == spec_rev => Some(r.seq),
                _ => None,
            })
            .max();
        // Caps first (v2.10.14): a plan validated after a cap is no way forward.
        let (mut schema, mut semantic) = (0u64, 0u64);
        for r in self.window(inv) {
            if let Payload::PlanRejected(p) = &r.payload {
                if p.reason == PlanRejectedReason::SchemaInvalid {
                    schema += 1;
                } else {
                    semantic += 1;
                }
            }
        }
        if let Some(max) = self.effective("max_schema_errors", &policy.limits)
            && schema > max
        {
            return Step::Block(Blocked::SchemaErrorCap { count: schema, max });
        }
        if semantic >= u64::from(policy.limits.max_plan_submissions) {
            return Step::Block(Blocked::AttemptCap);
        }
        if let Some(seq) = validated {
            return Step::Emit {
                key: "validated",
                facts: vec![seq],
                adopted: Vec::new(),
                spec_checked: None,
            };
        }
        self.render_step(policy, inv, self.session_attempt())
    }

    /// Attempts owned by agent_step invocations: an attempt reserved while an
    /// agent_step invocation is active is its; one reserved before any (the
    /// bound session's attempt `start` reserves) is the next one's.
    fn owned_attempts(
        &self,
        exp: &Expanded,
        inv: &Invocation,
    ) -> Vec<(Seq, crate::record::AttemptReserved)> {
        let mut owner: Option<String> = None;
        let mut pending: Vec<(Seq, crate::record::AttemptReserved)> = Vec::new();
        let mut mine = Vec::new();
        for r in &self.records {
            match &r.payload {
                Payload::NodeEntered(e) => {
                    owner = enter(exp, &e.path, &e.invocation, &mut pending, inv, &mut mine);
                }
                Payload::EdgeTaken(e) => {
                    owner = enter(
                        exp,
                        &e.to_path,
                        &e.to_invocation,
                        &mut pending,
                        inv,
                        &mut mine,
                    );
                }
                Payload::AttemptReserved(a) => match &owner {
                    Some(id) if *id == inv.id => mine.push((r.seq, a.clone())),
                    Some(_) => {}
                    None => pending.push((r.seq, a.clone())),
                },
                _ => {}
            }
        }
        if inv.id.is_empty() {
            mine.extend(pending);
        }
        mine
    }

    fn agent_step(&self, exp: &Expanded, policy: &Policy, inv: &Invocation) -> Step {
        let fans_out = exp.graph.nodes.iter().any(|n| n.kind == Kind::FanOut);
        // This CLI unit owns one work invocation and cannot reserve a retry
        // or generation for a re-entered work node, even after application.
        // In a graph with a fan_out the managed generations are the slices: a
        // run-scope agent_step (`orchestrate@1`'s survey) waits only for a
        // slice generation without its original supervisor's quiescent stop
        // receipt (proposal parallel-fanout §10.3, orchestrate F1) — a stopped
        // one is no reason to wait, and the ledger only grows.
        if self.records.iter().any(|r| {
            matches!(&r.payload, Payload::ManagedAllocated(a)
                if a.invocation != inv.id
                    && is_unretired_managed_allocation(&self.records, r)
                    && (!fans_out || !self.stopped_quiescent(r.task.as_deref(), a.attempt)))
        }) {
            return Step::Block(Blocked::UnknownUnresolved);
        }
        let owned = self.owned_attempts(exp, inv);
        let next_attempt = |task: &str| self.latest_attempt.get(task).copied().unwrap_or(0) + 1;
        let Some((seq, latest)) = owned.last().cloned() else {
            let task = self
                .session_attempt()
                .map_or_else(|| "t1".to_owned(), |(t, _)| t);
            return Step::Need(
                Decision::Spawn,
                Effect::Reserve {
                    attempt: next_attempt(&task),
                    task,
                    cause: AttemptCause::Initial,
                    invocation: inv.id.clone(),
                },
            );
        };
        // A managed run launches its run-scope work as a managed worker — but
        // in a graph with a fan_out the managed workers are the slices only:
        // a run-scope agent_step there (`orchestrate@1`'s survey) is the
        // orchestrator's, the run's host session (proposal orchestrate-mode
        // §2·§3).
        if !fans_out
            && self.records.iter().any(
                |r| matches!(&r.payload, Payload::RunCreated(c) if c.managed_worker == Some(true)),
            )
            && !self
                .records
                .iter()
                .any(|r| matches!(&r.payload, Payload::ManagedApplied(a) if a.invocation == inv.id))
        {
            return Step::Need(Decision::Spawn, Effect::None);
        }
        let failed = self.records.iter().any(|r| {
            r.seq > seq
                && matches!(r.payload, Payload::TaskFailed(_))
                && r.task.as_deref() == Some(latest.task.as_str())
                && r.attempt.is_none_or(|a| a == latest.attempt)
        });
        if failed {
            let retries = owned
                .iter()
                .filter(|(_, a)| a.cause == AttemptCause::Retry)
                .count() as u32;
            if retries >= policy.limits.max_attempts {
                return Step::Block(Blocked::AttemptCap);
            }
            return Step::Need(
                Decision::Spawn,
                Effect::Reserve {
                    attempt: next_attempt(&latest.task),
                    task: latest.task.clone(),
                    cause: AttemptCause::Retry,
                    invocation: inv.id.clone(),
                },
            );
        }
        // exited: a clean tree recorded in this invocation whose commit is
        // not the one it started from (the session committed and called
        // `continue`; a dirty tree is never evidenced, §9).
        // The round's window opens when its work may begin (§32.14,
        // 2026-10-29): for the first invocation of this node path, at the
        // `plan.validated` it is bound to — a commit made after the plan was
        // accepted but before the transition `continue` is this node's work
        // (the spec commit before it is not); for a rework round, at entry.
        let rework = self.records.iter().any(|r| {
            r.seq < inv.entered
                && matches!(&r.payload, Payload::EdgeTaken(e) if e.to_path == inv.path)
        });
        // 2026-11-07 (Stage 3 pilot, 3/6 on runs): a session that commits its
        // work before it submits the plan has that tree recorded at the plan
        // node; a window opened at `plan.validated` made that commit the
        // round's start, so a valid handoff never left the node. The first
        // round's window opens at the plan node's entry — the spec commit
        // (recorded before it) stays the start.
        let floor = if rework {
            inv.entered
        } else {
            let has_prior_agent_step = |after: Seq| {
                self.invocations.iter().any(|i| {
                    i.entered > after
                        && i.entered < inv.entered
                        && exp.node(&i.path).is_some_and(|n| n.kind == Kind::AgentStep)
                })
            };
            match self.last_entry_of(Kind::Plan, inv.entered) {
                0 => inv
                    .inputs
                    .get("plan.validated")
                    .copied()
                    .filter(|v| !has_prior_agent_step(*v))
                    .map_or(inv.entered, |v| v.min(inv.entered)),
                plan_entry if has_prior_agent_step(plan_entry) => inv.entered,
                plan_entry => plan_entry,
            }
        };
        let start = self
            .records
            .iter()
            .rev()
            .filter(|r| r.seq <= floor)
            .filter_map(|r| match &r.payload {
                Payload::EvidenceTree(t) if t.clean => Some(t.sha.clone()),
                _ => None,
            })
            .next();
        if let Some((tree_seq, sha)) = self.latest_tree()
            && tree_seq > floor
            && Some(&sha) != start.as_ref()
        {
            if policy.limits.decisions.is_some()
                && exp
                    .node(&inv.path)
                    .is_some_and(|n| n.scope == graph::Scope::Run)
            {
                // §35 5 (review C2): after an answer, only a tree recorded
                // after it leaves the node — the worker acts on the answer.
                if crate::decisions::last_blocking_answer(&self.records)
                    .is_some_and(|answer| tree_seq < answer)
                {
                    return self.render_step(
                        policy,
                        inv,
                        Some((latest.task.clone(), latest.attempt)),
                    );
                }
                // §35 4 (user decision 1): silence is not "no open decision".
                if crate::decisions::attested(&self.records, &sha).is_none() {
                    return Step::Wait(WaitOn::HandoffPending);
                }
            }
            if !self.missing_required_skill_reads(inv).is_empty() {
                return Step::Wait(WaitOn::SkillReadPending);
            }
            return Step::Emit {
                key: "exited",
                facts: vec![tree_seq],
                adopted: Vec::new(),
                spec_checked: None,
            };
        }
        self.render_step(policy, inv, Some((latest.task.clone(), latest.attempt)))
    }

    /// Required `index`-mode skill files (`SKILL.md` and manifest `inject[]`)
    /// that lack a matching full `skill.read` record for `inv`. Inline nodes
    /// are auto-satisfied and return an empty list.
    pub fn missing_required_skill_reads(&self, inv: &Invocation) -> Vec<(String, String)> {
        let Some(bundle) = self.records.iter().find_map(|r| match &r.payload {
            Payload::BundlePinned(b) => Some(b),
            _ => None,
        }) else {
            return Vec::new();
        };
        if bundle.skills_form.get(&inv.path).map(String::as_str) != Some("index") {
            return Vec::new();
        }
        let mut missing = Vec::new();
        for (name, sha, _, _) in bundle
            .skills_placements
            .get(&inv.path)
            .into_iter()
            .flatten()
        {
            let Some(pin) = bundle.skills.get(name) else {
                continue;
            };
            if !(pin.required_read || pin.locked) {
                continue;
            }
            let files = core::iter::once(("SKILL.md", sha.as_str())).chain(
                pin.inject
                    .iter()
                    .map(|f| (f.path.as_str(), f.sha256.as_str())),
            );
            for (rel, want_sha) in files {
                let satisfied = self.records.iter().any(|r| {
                    matches!(
                        &r.payload,
                        Payload::SkillRead(sr)
                            if sr.invocation == inv.id
                                && sr.skill == *name
                                && sr.file == rel
                                && sr.sha256 == want_sha
                                && sr.coverage == crate::record::ReadCoverage::Full
                    )
                });
                if !satisfied {
                    missing.push((name.clone(), rel.to_owned()));
                }
            }
        }
        missing
    }

    /// Missing required skill reads for the currently active invocation (if any).
    pub fn missing_required_skill_reads_current(&self) -> Vec<(String, String)> {
        let Some(inv) = self.active() else {
            return Vec::new();
        };
        self.missing_required_skill_reads(inv)
    }

    /// The latest `evidence.tree`, if it is clean and names its own target:
    /// `(seq, sha)`. A dirty latest observation is no tree (§9).
    /// The entry seq of the latest invocation of a `kind` node entered
    /// before `before` (0 when there is none).
    fn last_entry_of(&self, kind: Kind, before: Seq) -> Seq {
        let Some(exp) = self.graph() else {
            return 0;
        };
        self.invocations
            .iter()
            .filter(|i| i.entered < before)
            .filter(|i| exp.node(&i.path).is_some_and(|n| n.kind == kind))
            .map(|i| i.entered)
            .max()
            .unwrap_or(0)
    }

    fn latest_tree(&self) -> Option<(Seq, String)> {
        self.records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::EvidenceTree(t) => Some((r.seq, t)),
                _ => None,
            })
            .and_then(|(seq, t)| {
                // A tree back at the integration base is no commit (v2.10.13).
                (t.clean && t.sha == t.diff.target_oid && t.diff.target_oid != t.diff.base_oid)
                    .then(|| (seq, t.sha.clone()))
            })
    }

    /// The tree hash a verify receipt must name for the latest tree (INV-5,
    /// v2.10.13): the tree's own `tree_hash`, or its sha for a tree recorded
    /// without one.
    fn observed_tree_hash(&self) -> Option<String> {
        self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some(t.tree_hash.clone().unwrap_or_else(|| t.sha.clone())),
            _ => None,
        })
    }

    fn latest_tree_paths(&self) -> Option<(Vec<String>, bool)> {
        self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) if t.clean && t.sha == t.diff.target_oid => {
                Some((t.changed_paths.clone(), t.changed_paths_truncated))
            }
            Payload::EvidenceTree(_) => Some((Vec::new(), true)),
            _ => None,
        })
    }

    /// The verify state of the latest clean tree within `window_from`:
    /// `(sha, stacks without a route-key result, the blocked reason a
    /// non-key result holds, the keys, receipt seqs)`.
    ///
    /// `green`·`fail`·`error` are route keys; `error` routes to `@blocked`
    /// in `core-stage1` (§10.3 G-P10). No result or `incomplete` → verify;
    /// `unavailable` → `gate_unavailable` (#382); `invalid(checkout_changed)`
    /// → `verify_invalid`, `invalid(metadata_changed)` →
    /// `repo_metadata_tampered` (§9 bracket). None of them consumes an
    /// attempt.
    fn verify_state(&self, policy: &Policy, window_from: Seq) -> Option<VerifyState> {
        let (_, sha) = self.latest_tree()?;
        let (paths, truncated) = self.latest_tree_paths().unwrap_or((Vec::new(), true));
        let observed = self.observed_tree_hash();
        let stacks = affected(&policy.stacks, &paths, truncated, policy.verify_stacks);
        type LatestVerify<'a> = (Option<&'a str>, (Seq, VerifyResult, Option<String>));
        let mut latest: Vec<LatestVerify<'_>> = Vec::new();
        for r in self.records.iter().filter(|r| r.seq > window_from) {
            if let Payload::EvidenceVerify(v) = &r.payload
                && v.sha == sha
                && Some(&v.tree_hash) == observed.as_ref()
            {
                let key = v.stack_id.as_deref();
                let val = (r.seq, v.result, v.reason.clone());
                if let Some(entry) = latest.iter_mut().find(|(k, _)| *k == key) {
                    entry.1 = val;
                } else {
                    latest.push((key, val));
                }
            }
        }
        let mut st = VerifyState {
            sha: sha.clone(),
            unsettled: Vec::new(),
            blocked: None,
            keys: BTreeSet::new(),
            receipts: Vec::new(),
        };
        let mut rank: Option<u8> = None;
        for id in stacks {
            let own = latest
                .iter()
                .find(|(k, _)| *k == Some(id.as_str()))
                .map(|(_, v)| v);
            let any = latest.iter().find(|(k, _)| k.is_none()).map(|(_, v)| v);
            let found = match (own, any) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            let held = match found {
                Some((seq, VerifyResult::Green, _)) => {
                    st.keys.insert("green");
                    st.receipts.push(*seq);
                    continue;
                }
                Some((seq, VerifyResult::Fail, _)) => {
                    st.keys.insert("fail");
                    st.receipts.push(*seq);
                    continue;
                }
                None | Some((_, VerifyResult::Incomplete, _)) => {
                    st.unsettled.push(id);
                    continue;
                }
                Some((seq, VerifyResult::Error, _)) => {
                    st.keys.insert("error");
                    st.receipts.push(*seq);
                    st.unsettled.push(id);
                    continue;
                }
                Some((_, VerifyResult::Invalid, reason))
                    if reason.as_deref() == Some("metadata_changed") =>
                {
                    (0, Blocked::RepoMetadataTampered)
                }
                Some((_, VerifyResult::Unavailable, _)) => (1, Blocked::GateUnavailable),
                Some((_, VerifyResult::Invalid, _)) => (2, Blocked::VerifyInvalid),
            };
            st.unsettled.push(id);
            if rank.is_none_or(|r| held.0 < r) {
                rank = Some(held.0);
                st.blocked = Some(held.1);
            }
        }
        Some(st)
    }

    fn verify_step(&self, policy: &Policy, inv: &Invocation) -> Step {
        // The integration verify has no cache (§9): only this invocation's
        // receipts count (#3).
        let Some(st) = self.verify_state(policy, inv.entered) else {
            return self.render_step(policy, inv, self.session_attempt());
        };
        if let Some(blocked) = st.blocked {
            return Step::Block(blocked);
        }
        let pending: Vec<String> = st
            .unsettled
            .iter()
            .filter(|_| !st.keys.contains("error"))
            .cloned()
            .collect();
        if !pending.is_empty() {
            return Step::Need(
                Decision::Verify {
                    sha: st.sha,
                    stacks: pending,
                },
                Effect::None,
            );
        }
        let key = if st.keys.contains("error") {
            // A missing receipt next to an error is still the error: the
            // environment failed (G-P10) and `continue` re-runs it.
            "error"
        } else if st.keys.contains("fail") {
            "fail"
        } else if st.unsettled.is_empty() {
            "green"
        } else {
            return Step::Need(
                Decision::Verify {
                    sha: st.sha,
                    stacks: st.unsettled,
                },
                Effect::None,
            );
        };
        let adopted = st.receipts.iter().map(|s| (*s, st.sha.clone())).collect();
        Step::Emit {
            key,
            facts: st.receipts,
            adopted,
            spec_checked: None,
        }
    }

    fn has_fresh_test_first(&self, sha: &str) -> bool {
        self.records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::EvidenceTestFirst(e) => Some(
                    e.green.sha == sha
                        && (e.kind == crate::record::TestFirstKind::Repair || e.red.is_some()),
                ),
                _ => None,
            })
            .unwrap_or(false)
    }

    fn has_fresh_contract(&self, sha: &str) -> bool {
        self.records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::EvidenceContract(e) => Some(e.broken.is_empty() && e.head.sha == sha),
                _ => None,
            })
            .unwrap_or(false)
    }

    fn has_fresh_verify(&self, policy: &Policy, sha: &str) -> bool {
        let Some(st) = self.verify_state(policy, 0) else {
            return false;
        };
        st.sha == sha
            && st.unsettled.is_empty()
            && !st.keys.contains("fail")
            && !st.keys.contains("error")
            && st.blocked.is_none()
    }

    fn fresh_evidence_ok(&self, policy: &Policy, exp: &Expanded, sha: &str) -> bool {
        for node in exp.fresh_nodes() {
            let ok = match node.kind {
                Kind::TestFirst => self.has_fresh_test_first(sha),
                Kind::Contract => self.has_fresh_contract(sha),
                Kind::Verify => self.has_fresh_verify(policy, sha),
                _ => true,
            };
            if !ok {
                return false;
            }
        }
        true
    }

    fn review_step(&self, policy: &Policy, inv: &Invocation, node: &graph::Node) -> Step {
        let Some((tree_seq, sha)) = self.latest_tree() else {
            return Step::Need(Decision::Review, Effect::None);
        };
        if let Some(exp) = self.graph() {
            let pre_verify_stale = exp
                .fresh_nodes_for(&node.name)
                .iter()
                .any(|n| match n.kind {
                    Kind::TestFirst => !self.has_fresh_test_first(&sha),
                    Kind::Contract => !self.has_fresh_contract(&sha),
                    _ => false,
                });
            if pre_verify_stale {
                return Step::Emit {
                    key: "stale",
                    facts: vec![tree_seq],
                    adopted: Vec::new(),
                    spec_checked: None,
                };
            }
        }
        // A review judges only a verified `(sha, tree_hash)` (v2.10.14): the
        // receipts since the verify invocation that led here, or written for
        // a later commit while the review ran.
        let from = self.last_entry_of(Kind::Verify, inv.entered);
        let Some(st) = self.verify_state(policy, from) else {
            return Step::Need(Decision::Review, Effect::None);
        };
        if let Some(blocked) = st.blocked {
            return Step::Block(blocked);
        }
        if !st.unsettled.is_empty() {
            return Step::Need(
                Decision::Verify {
                    sha: st.sha,
                    stacks: st.unsettled,
                },
                Effect::None,
            );
        }
        if st.keys.contains("fail") {
            let adopted = st.receipts.iter().map(|s| (*s, sha.clone())).collect();
            return Step::Emit {
                key: "request-changes",
                facts: st.receipts,
                adopted,
                spec_checked: None,
            };
        }
        let tree_hash = self.observed_tree_hash().unwrap_or_else(|| sha.clone());
        let min = node.param_u64("min_approvals").unwrap_or(2).max(2);
        let mut latest: Vec<(&str, (Seq, ReviewVerdict))> = Vec::new();
        let mut unavailable = 0u64;
        for r in self.window(inv) {
            if let Payload::EvidenceReview(v) = &r.payload
                && v.sha == sha
                && v.tree_hash == tree_hash
            {
                if v.verdict == ReviewVerdict::Unavailable {
                    unavailable += 1;
                } else if let Some(entry) = latest.iter_mut().find(|(k, _)| *k == v.reviewer) {
                    entry.1 = (r.seq, v.verdict);
                } else {
                    latest.push((v.reviewer.as_str(), (r.seq, v.verdict)));
                }
            }
        }
        crate::sort::by(&mut latest, &mut |a, b| a.0.cmp(b.0));
        if let Some((_, (seq, _))) = latest
            .iter()
            .find(|(_, (_, v))| *v == ReviewVerdict::RequestChanges)
        {
            return Step::Emit {
                key: "request-changes",
                facts: vec![*seq],
                adopted: vec![(*seq, sha)],
                spec_checked: None,
            };
        }
        let approvals: Vec<Seq> = latest
            .iter()
            .filter(|(_, (_, v))| *v == ReviewVerdict::Approve)
            .map(|(_, (s, _))| *s)
            .collect();
        if approvals.len() as u64 >= min {
            let adopted = approvals.iter().map(|s| (*s, sha.clone())).collect();
            return Step::Emit {
                key: "approve",
                facts: approvals,
                adopted,
                spec_checked: None,
            };
        }
        if !crate::budget::pending_review(&self.records, &inv.id)
            && let Err(blocked) = crate::budget::admission(
                &self.records,
                policy.limits.controller_budget.as_ref(),
                min,
            )
        {
            return Step::Block(blocked);
        }
        // An unusable verdict is retried once without consuming a round.
        if unavailable >= 2 {
            return Step::Block(Blocked::ReviewUnavailable);
        }
        Step::Need(Decision::Review, Effect::None)
    }

    /// `evidence.spec`/`approval.spec_item` for every criterion of the
    /// latest spec rev at `sha`: `(met seqs, missing ids)`.
    fn spec_evidence(&self, sha: &str) -> (Vec<Seq>, Vec<String>) {
        let Some((rev, items)) = spec_latest(&self.records) else {
            return (Vec::new(), vec!["spec".to_owned()]);
        };
        let mut met = Vec::new();
        let mut missing = Vec::new();
        for item in &items {
            let found = criterion_receipt(&self.records, item, rev, Some(sha));
            match found {
                Some((seq, true)) => met.push(seq),
                _ => missing.push(item.spec_id.clone()),
            }
        }
        (met, missing)
    }

    fn spec_check_step(&self) -> Step {
        let Some((_, sha)) = self.latest_tree() else {
            return Step::Emit {
                key: "unmet",
                facts: Vec::new(),
                adopted: Vec::new(),
                spec_checked: Some((SpecCheckResult::Unmet, vec!["tree".to_owned()])),
            };
        };
        let (met, missing) = self.spec_evidence(&sha);
        let adopted = met.iter().map(|s| (*s, sha.clone())).collect();
        if missing.is_empty() {
            Step::Emit {
                key: "met",
                facts: met,
                adopted,
                spec_checked: Some((SpecCheckResult::Met, Vec::new())),
            }
        } else {
            Step::Emit {
                key: "unmet",
                facts: met,
                adopted,
                spec_checked: Some((SpecCheckResult::Unmet, missing)),
            }
        }
    }

    /// The fixed `done` premise (§9 완료 의미, V10): every affected stack
    /// green at int HEAD, every criterion's evidence, two independent
    /// approvals at that sha, integrity, a clean tree, current spec/plan
    /// revs and no pending spec delta.
    fn done_step(&self, policy: &Policy, inv: &Invocation) -> Step {
        let tree_key = |r: &Record| match &r.payload {
            Payload::EvidenceTree(t) => Some((t.sha.clone(), t.tree_hash.clone())),
            _ => None,
        };
        if let Some((tree_seq, _)) = self.latest_tree()
            && tree_seq > inv.entered
        {
            let at_entry = self
                .records
                .iter()
                .filter(|r| r.seq < inv.entered)
                .rev()
                .find_map(tree_key);
            let now = self.records.iter().rev().find_map(tree_key);
            if at_entry != now {
                return Step::Emit {
                    key: "stale",
                    facts: vec![tree_seq],
                    adopted: Vec::new(),
                    spec_checked: None,
                };
            }
        }
        let Some((tree_seq, sha)) = self.latest_tree() else {
            return Step::Block(Blocked::DoneUnmet {
                missing: vec!["tree".to_owned()],
            });
        };
        if let Some(exp) = self.graph()
            && !self.fresh_evidence_ok(policy, &exp, &sha)
        {
            return Step::Emit {
                key: "stale",
                facts: vec![tree_seq],
                adopted: Vec::new(),
                spec_checked: None,
            };
        }
        let mut missing: Vec<String> = Vec::new();
        let mut adopted = vec![(tree_seq, sha.clone())];
        if let Some(st) = self.verify_state(policy, 0) {
            for id in &st.unsettled {
                missing.push(format!("verify:{id}"));
            }
            if st.keys.contains("fail") || st.keys.contains("error") {
                missing.push("verify".to_owned());
            }
            adopted.extend(st.receipts.iter().map(|s| (*s, sha.clone())));
        }
        let (met, spec_missing) = self.spec_evidence(&sha);
        missing.extend(spec_missing.into_iter().map(|id| format!("spec:{id}")));
        adopted.extend(met.iter().map(|s| (*s, sha.clone())));
        let tree_hash = self.observed_tree_hash().unwrap_or_else(|| sha.clone());
        let mut reviewers: Vec<(&str, (Seq, ReviewVerdict))> = Vec::new();
        for r in &self.records {
            if let Payload::EvidenceReview(v) = &r.payload
                && v.sha == sha
                && v.tree_hash == tree_hash
                && v.verdict != ReviewVerdict::Unavailable
            {
                let key = v.reviewer.as_str();
                if let Some((_, slot)) = reviewers.iter_mut().find(|(k, _)| *k == key) {
                    *slot = (r.seq, v.verdict);
                } else {
                    reviewers.push((key, (r.seq, v.verdict)));
                }
            }
        }
        let approvals: Vec<Seq> = reviewers
            .iter()
            .filter(|(_, (_, v))| *v == ReviewVerdict::Approve)
            .map(|(_, (s, _))| *s)
            .collect();
        if approvals.len() < 2 {
            missing.push("review".to_owned());
        }
        adopted.extend(approvals.iter().map(|s| (*s, sha.clone())));
        // The controller's integrity receipt for the target is required
        // (v2.10.14, fail-closed). `policy.integrity` is no 1a pin key: the
        // kit rule is warn for `write_scope_violation` (stage 1
        // `enforcement: none`, §9) and block for every other flag.
        let integrity = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceIntegrity(i)
                if i.sha == sha && i.tree_hash.as_deref().unwrap_or(&i.sha) == tree_hash =>
            {
                Some((r.seq, i))
            }
            _ => None,
        });
        let integrity_blocks = match integrity {
            None => true,
            Some((seq, i)) => {
                let f = &i.flags;
                let blocks = !i.ok
                    && (f.test_deleted.is_some()
                        || f.skip_added.is_some()
                        || f.assert_weakened.is_some()
                        || f.runner_tampered.is_some()
                        || f.composition_changed.is_some()
                        || f.team_pin_changed.is_some()
                        || f.verification_target_changed.is_some());
                if !blocks {
                    adopted.push((seq, sha.clone()));
                }
                blocks
            }
        };
        if integrity_blocks {
            missing.push("integrity".to_owned());
        }
        let spec_rev = spec_latest(&self.records).map(|(rev, _)| rev);
        let plan_rev = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::PlanValidated(p) => Some(p.spec_rev),
            _ => None,
        });
        if spec_rev.is_some() && plan_rev != spec_rev {
            missing.push("plan_rev".to_owned());
        }
        if crate::specdelta::pending(&self.records).is_some() {
            missing.push("spec_delta_unconfirmed".to_owned());
        }
        // §35 5: every unanswered blocking decision (a fixed premise).
        if policy.limits.decisions.is_some() {
            for (_, id) in crate::decisions::open_blocking(&self.records) {
                missing.push(format!("decision:{id}"));
            }
        }
        if !missing.is_empty() {
            return Step::Block(Blocked::DoneUnmet { missing });
        }
        crate::sort::ord(&mut adopted);
        adopted.dedup();
        Step::Need(
            Decision::Done,
            Effect::Done {
                invocation: inv.id.clone(),
                sha,
                adopted,
                disposition: graph::Disposition::Pr,
            },
        )
    }

    /// The fixed `done(report)` premise (proposal figure-out-graph §3.3):
    /// a clean tree, the bound `evidence.findings` at that sha, and the
    /// latest person's decision on exactly that report's digest recorded
    /// after it is `approve`; no pending spec delta and no open blocking
    /// decision. A HEAD that moved past the approved report is `stale`
    /// (back to findings, which judges the new HEAD) — never a done.
    fn done_report_step(&self, policy: &Policy, inv: &Invocation) -> Step {
        let tree_key = |r: &Record| match &r.payload {
            Payload::EvidenceTree(t) => Some((t.sha.clone(), t.tree_hash.clone())),
            _ => None,
        };
        if let Some((tree_seq, _)) = self.latest_tree()
            && tree_seq > inv.entered
        {
            let at_entry = self
                .records
                .iter()
                .filter(|r| r.seq < inv.entered)
                .rev()
                .find_map(tree_key);
            if at_entry != self.records.iter().rev().find_map(tree_key) {
                return Step::Emit {
                    key: "stale",
                    facts: vec![tree_seq],
                    adopted: Vec::new(),
                    spec_checked: None,
                };
            }
        }
        let Some((tree_seq, sha)) = self.latest_tree() else {
            return Step::Block(Blocked::DoneUnmet {
                missing: vec!["tree".to_owned()],
            });
        };
        let findings = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceFindings(f) if f.sha == sha => Some((r.seq, f)),
            _ => None,
        });
        let Some((findings_seq, findings)) = findings else {
            // The approved report is not at HEAD: judge HEAD again.
            return Step::Emit {
                key: "stale",
                facts: vec![tree_seq],
                adopted: Vec::new(),
                spec_checked: None,
            };
        };
        let mut missing: Vec<String> = Vec::new();
        let mut adopted = vec![(tree_seq, sha.clone())];
        match (&findings.sha256, findings.unbound.is_empty()) {
            (Some(digest), true) => {
                adopted.push((findings_seq, sha.clone()));
                let decision = self
                    .records
                    .iter()
                    .rev()
                    .filter(|r| r.seq > findings_seq)
                    .find_map(|r| match &r.payload {
                        Payload::ApprovalFindings(a)
                            if a.display_sha256 == *digest
                                && a.authorized_by.kind != crate::record::PrincipalKind::Worker =>
                        {
                            Some((r.seq, a.decision))
                        }
                        _ => None,
                    });
                match decision {
                    Some((seq, crate::record::ApproveOrReject::Approve)) => {
                        adopted.push((seq, sha.clone()));
                    }
                    _ => missing.push("approval".to_owned()),
                }
            }
            _ => missing.push("findings".to_owned()),
        }
        if crate::specdelta::pending(&self.records).is_some() {
            missing.push("spec_delta_unconfirmed".to_owned());
        }
        if policy.limits.decisions.is_some() {
            for (_, id) in crate::decisions::open_blocking(&self.records) {
                missing.push(format!("decision:{id}"));
            }
        }
        if !missing.is_empty() {
            return Step::Block(Blocked::DoneUnmet { missing });
        }
        crate::sort::ord(&mut adopted);
        adopted.dedup();
        Step::Need(
            Decision::Done,
            Effect::Done {
                invocation: inv.id.clone(),
                sha,
                adopted,
                disposition: graph::Disposition::Report,
            },
        )
    }

    /// The verify `continue` should run now: the active verify invocation's
    /// sha and its stacks without a route-key result (also when a non-key
    /// result blocks or an `error` routed to `@blocked`: those are
    /// re-evaluated by re-running, §6 재평가형).
    pub fn verify_job(&self) -> Option<(String, Vec<String>)> {
        let policy = self.policy()?;
        let exp = self.graph()?;
        let inv = self.active()?;
        let from = match exp.node(&inv.path)?.kind {
            Kind::Verify => inv.entered,
            // A review waits for the verify of the sha it judges (v2.10.14).
            Kind::Review => self.last_entry_of(Kind::Verify, inv.entered),
            _ => return None,
        };
        let st = self.verify_state(&policy, from)?;
        (!st.unsettled.is_empty()).then_some((st.sha, st.unsettled))
    }

    fn waiting_probe(&self, kind: Kind) -> Option<&Invocation> {
        let exp = self.graph()?;
        let inv = self.active()?;
        if exp.node(&inv.path)?.kind != kind
            || self.decide()
                != (Decision::Wait {
                    on: WaitOn::NoHandler,
                })
        {
            return None;
        }
        Some(inv)
    }

    /// The `test_first` probe `continue` should run now (proposal
    /// `bugfix-evidence-graph.md` §3.2): the active `test_first`
    /// invocation without a bound `evidence.test_first`, and the latest
    /// clean tree's sha (HEAD).
    pub fn test_first_job(&self) -> Option<(String, String)> {
        let inv = self.waiting_probe(Kind::TestFirst)?;
        let (_, sha) = self.latest_tree()?;
        Some((inv.id.clone(), sha))
    }
}

impl State {
    /// The `findings` probe `continue` should run now (proposal
    /// `figure-out-graph.md` §3.1): the active `findings` invocation without
    /// a bound `evidence.findings`. The probe reads the latest tree itself
    /// (a dirty one is `not_clean`).
    pub fn findings_job(&self) -> Option<String> {
        Some(self.waiting_probe(Kind::Findings)?.id.clone())
    }

    /// The report a person is asked to decide on now: the active invocation
    /// is an `approval` node waiting for the user on its display (proposal
    /// `figure-out-graph.md` §3.4). `None` in every other state — a CI run
    /// included (nobody decides there).
    pub fn approval_due(&self) -> Option<ApprovalDue> {
        let exp = self.graph()?;
        let inv = self.active()?;
        let node = exp.node(&inv.path)?;
        if node.kind != Kind::Approval
            || self.decide()
                != (Decision::Wait {
                    on: WaitOn::UserDecisionPending,
                })
        {
            return None;
        }
        self.approval_display(&exp, inv, node)
    }

    /// The `contract` probe `continue` should run now (proposal
    /// `refactor-contract-graph.md` §3.2): the active `contract` invocation
    /// without a bound `evidence.contract`, and the latest clean tree's sha.
    pub fn contract_job(&self) -> Option<(String, String)> {
        let inv = self.waiting_probe(Kind::Contract)?;
        let (_, sha) = self.latest_tree()?;
        Some((inv.id.clone(), sha))
    }
}

/// Attach the pending (pre-agent_step) attempts to the agent_step
/// invocation entered at `path`; returns the new owner.
fn enter(
    exp: &Expanded,
    path: &str,
    id: &str,
    pending: &mut Vec<(Seq, crate::record::AttemptReserved)>,
    inv: &Invocation,
    mine: &mut Vec<(Seq, crate::record::AttemptReserved)>,
) -> Option<String> {
    if exp.node(path).is_some_and(|n| n.kind == Kind::AgentStep) {
        if id == inv.id {
            mine.append(pending);
        } else {
            pending.clear();
        }
        Some(id.to_owned())
    } else {
        None
    }
}

struct VerifyState {
    sha: String,
    unsettled: Vec<String>,
    blocked: Option<Blocked>,
    keys: BTreeSet<&'static str>,
    receipts: Vec<Seq>,
}

fn latest_seq(records: &[Record], pred: impl Fn(&Payload) -> bool) -> Option<Seq> {
    records
        .iter()
        .rev()
        .find(|r| pred(&r.payload))
        .map(|r| r.seq)
}

/// `approval.spec_item.item_digest` = `sha256(canonical{spec_id,
/// requirement, verifier})` (v2.10.14): an approval holds while the item's
/// content is the approved one.
pub fn item_digest(item: &SpecItem) -> String {
    let value = serde_json::to_value(item).unwrap_or(Value::Null);
    crate::ledger::sha256_hex(&crate::ledger::canonical(&value))
}

/// The latest receipt that settles `item` at `rev` (`(seq, met)`): a
/// controller `evidence.spec` of the current rev with the item's verifier
/// (at `sha` when given), or a manual approval of the item's digest.
pub fn criterion_receipt(
    records: &[Record],
    item: &SpecItem,
    rev: u64,
    sha: Option<&str>,
) -> Option<(Seq, bool)> {
    let digest = (item.verifier.kind == VerifierKind::Manual).then(|| item_digest(item));
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::EvidenceSpec(e)
            if item.verifier.kind != VerifierKind::Manual
                && e.spec_id == item.spec_id
                && e.spec_rev == rev
                && e.verifier == item.verifier
                && sha.is_none_or(|s| e.sha == s) =>
        {
            Some((r.seq, e.met))
        }
        Payload::ApprovalSpecItem(a)
            if digest.as_deref() == Some(a.item_digest.as_str())
                && a.spec_id == item.spec_id
                && a.spec_rev <= rev
                && a.authorized_by.kind != crate::record::PrincipalKind::Worker =>
        {
            Some((r.seq, true))
        }
        _ => None,
    })
}

/// `(rev, items)` of the latest spec revision: rev 1 items with every
/// `spec.delta_confirmed` applied in order (§9).
pub fn spec_latest(records: &[Record]) -> Option<(u64, Vec<SpecItem>)> {
    let mut current: Option<(u64, Vec<SpecItem>)> = None;
    for record in records {
        match &record.payload {
            Payload::SpecBaselined(b) if current.is_none() => {
                current = Some((b.rev, b.items.clone()));
            }
            Payload::SpecDeltaConfirmed(d) => {
                let Some((rev, items)) = current.as_mut() else {
                    continue;
                };
                for change in &d.items {
                    items.retain(|i| i.spec_id != change.spec_id);
                    if change.kind != DeltaKind::Deleted {
                        items.push(SpecItem {
                            spec_id: change.spec_id.clone(),
                            requirement: change.requirement_after.clone().unwrap_or_default(),
                            verifier: change.verifier.clone(),
                        });
                    }
                }
                *rev = d.rev;
            }
            _ => {}
        }
    }
    current
}

/// Fold `records` into a state.
pub fn fold(records: &[Record]) -> State {
    let mut state = State::default();
    for record in records {
        state.apply(record);
    }
    state
}

// --- fan-out and integration (proposal parallel-fanout §3) -------------------------------------

/// What one task instance needs now (proposal parallel-fanout §3.2–§3.7).
#[allow(clippy::large_enum_variant)]
enum Inst {
    /// At its exit `evidenced`: the seq of its `task.evidenced`.
    Exited(Seq),
    Blocked(Blocked),
    /// A controller step: enter the instance, reserve, take an edge, verify.
    Act(Decision, Effect),
    /// The reserved attempt waits for its managed launch.
    Spawn,
    /// A launched generation whose stop or collection is not recorded yet.
    Running,
    /// The instance's new attempt waits until an earlier generation of its
    /// task — this attempt, launched before a revision gave the fan_out a new
    /// instance of the task — has stopped (INV-4).
    Deferred(u64),
}

/// A branch candidate the controller published (`task.published`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Published {
    pub seq: Seq,
    pub task: String,
    pub attempt: u64,
    pub candidate: String,
    pub tree_hash: String,
    pub base_oid: String,
    pub changed_paths: Vec<String>,
    pub truncated: bool,
}

/// The task verify `continue` runs now: `(task, attempt, sha, stacks)`.
pub type TaskVerifyJob = (String, u64, String, Vec<String>);

/// The integration `continue` carries out now (proposal parallel-fanout
/// §3.3): the recorded integration heads (`base, merged…`, the last is the
/// expected int HEAD) and the next evidenced candidate to merge, in
/// `task_id` order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct IntegrateJob {
    pub chain: Vec<String>,
    /// `(task, attempt, candidate, the int HEAD it was based on)`.
    pub next: Option<(String, u64, String, String)>,
}

pub fn is_unretired_managed_allocation(records: &[Record], record: &Record) -> bool {
    matches!(&record.payload, Payload::ManagedAllocated(a)
    if !record.task.as_deref().is_some_and(|task| {
        managed_unstarted_retired(records, task, a.attempt)
            || managed_pause_retired(records, record, task, a)
    }))
}

pub fn serial_managed_allocation(records: &[Record]) -> Option<(&Record, &ManagedAllocated)> {
    records.iter().rev().find_map(|r| {
        let Payload::ManagedAllocated(a) = &r.payload else {
            return None;
        };
        is_unretired_managed_allocation(records, r).then_some((r, a))
    })
}

fn managed_pause_retired(
    records: &[Record],
    allocation: &Record,
    task: &str,
    a: &crate::record::ManagedAllocated,
) -> bool {
    let Some((resume, _)) = records.windows(2).enumerate().find(|(_, batch)| {
        matches!(batch[0].payload, Payload::RunResumed(_))
            && matches!(&batch[1].payload, Payload::AttemptReserved(r)
                if r.task == task && r.cause == AttemptCause::Resume
                    && batch[1].task.as_deref() == Some(task) && batch[1].attempt == Some(r.attempt)
                    && r.supersedes_attempt == Some(a.attempt)
                    && a.attempt.checked_add(1) == Some(r.attempt))
    }) else {
        return false;
    };
    managed_stopped_during_pause(&records[..resume], allocation)
}

pub fn managed_stopped_during_pause(records: &[Record], allocation: &Record) -> bool {
    let Payload::ManagedAllocated(a) = &allocation.payload else {
        return false;
    };
    let Some(task) = allocation.task.as_deref() else {
        return false;
    };
    if !session_reserved(records)
        .is_some_and(|r| r.task == task && r.attempt == a.attempt)
        || records.iter().any(|r| {
            matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == task && c.attempt == a.attempt)
        })
    {
        return false;
    }
    let Some(pause) = records
        .iter()
        .rev()
        .find(|r| matches!(r.payload, Payload::RunPaused(_) | Payload::RunResumed(_)))
        .filter(|r| matches!(r.payload, Payload::RunPaused(_)))
    else {
        return false;
    };
    managed_generation_stop(records, allocation).is_some_and(|(started_at, _, stopped_at, stop)| {
        started_at < pause.seq
            && pause.seq < stopped_at
            && stop.quiescent
            && !stop.interrupted
            && !stop.escaped
            && stop.exit_code.is_none()
            && stop.signal == Some(9)
            && stop.spawn_errno.is_none()
    })
}

pub fn serial_managed_result<'a>(
    records: &'a [Record],
    allocation: &Record,
) -> Option<&'a ManagedStarted> {
    let (_, started, _, stopped) = managed_generation_stop(records, allocation)?;
    let invalidated = records.iter().any(|r| {
        matches!(&r.payload, Payload::AttemptCancelled(c)
            if Some(c.task.as_str()) == allocation.task.as_deref() && Some(c.attempt) == allocation.attempt)
            || (r.task == allocation.task
                && r.attempt == allocation.attempt
                && (matches!(r.payload, Payload::TaskFailed(_))
                    || matches!(&r.payload, Payload::ProviderError(p) if p.kind == ProviderKind::Worker)))
    });
    (stopped.serial_result_collectible() && !invalidated).then_some(started)
}

fn managed_generation_stop<'a>(
    records: &'a [Record],
    allocation: &Record,
) -> Option<(Seq, &'a ManagedStarted, Seq, &'a ManagedStopped)> {
    let Payload::ManagedAllocated(a) = &allocation.payload else {
        return None;
    };
    let task = allocation.task.as_deref()?;
    if allocation.attempt != Some(a.attempt) {
        return None;
    }
    let mut facts = records.iter().filter(|r| {
        r.seq > allocation.seq
            && r.task.as_deref() == Some(task)
            && r.attempt == Some(a.attempt)
            && matches!(
                r.payload,
                Payload::ManagedStarted(_) | Payload::ManagedStopped(_)
            )
    });
    let started = facts.next()?;
    let Payload::ManagedStarted(start) = &started.payload else {
        return None;
    };
    if start.attempt != a.attempt
        || start.generation != a.generation
        || start.invocation != a.invocation
    {
        return None;
    }
    let stopped = facts.next()?;
    match &stopped.payload {
        Payload::ManagedStopped(s)
            if s.attempt == a.attempt
                && s.generation == a.generation
                && s.invocation == a.invocation =>
        {
            Some((started.seq, start, stopped.seq, s))
        }
        _ => None,
    }
}

pub fn managed_pause_cancelled_retired(records: &[Record], task: &str, attempt: u64) -> bool {
    let Some(cancel_seq) = records.iter().find_map(|r| match &r.payload {
        Payload::AttemptCancelled(c) if c.task == task && c.attempt == attempt => Some(r.seq),
        _ => None,
    }) else {
        return false;
    };
    records.iter().any(|r| {
        r.seq > cancel_seq
            && matches!(&r.payload, Payload::AttemptReserved(a)
                if a.task == task
                    && a.cause == AttemptCause::Resume
                    && a.supersedes_attempt == Some(attempt))
    })
}

pub fn managed_unstarted_retired(records: &[Record], task: &str, attempt: u64) -> bool {
    let mine = || {
        records
            .iter()
            .filter(|r| r.task.as_deref() == Some(task) && r.attempt == Some(attempt))
    };
    records.iter().any(|r| {
        matches!(&r.payload, Payload::AttemptReserved(a)
            if a.task == task && a.cause == AttemptCause::Resume
                && a.supersedes_attempt == Some(attempt))
    }) && mine().any(|r| matches!(r.payload, Payload::ManagedAllocated(_)))
        && !mine().any(|r| {
            matches!(
                r.payload,
                Payload::ManagedStarted(_)
                    | Payload::WorkerStarted(_)
                    | Payload::ManagedStopped(_)
                    | Payload::AttemptCancelled(_)
            )
        })
}

/// A generation a SPEC revision replaced and the controller cancelled
/// (proposal parallel-fanout §10.3 decision 2): its task has a new instance
/// since ([`State::generation_kept`] is `Some(false)`) and its cancel is
/// recorded. The one judgement the collector and the recovery view share.
pub fn replaced_and_cancelled(records: &[Record], task: &str, attempt: u64) -> bool {
    let Some(launch) = records.iter().find(|r| {
        matches!(&r.payload, Payload::ManagedAllocated(x) if r.task.as_deref() == Some(task) && x.attempt == attempt)
    }) else {
        return false;
    };
    records.iter().any(|r| {
        matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == task && c.attempt == attempt)
    }) && records
        .iter()
        .any(|r| r.seq > launch.seq && matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
        && fold(records).generation_kept(task, launch.seq) == Some(false)
}

impl State {
    /// Every invocation, run-scope and task instance (ids and fuel count both).
    pub fn count(&self) -> usize {
        self.invocations.len() + self.instances.values().map(Vec::len).sum::<usize>()
    }

    fn fan_out_active(&self) -> Option<(Expanded, Policy, Invocation, graph::Node)> {
        let exp = self.graph()?;
        let policy = self.policy()?;
        let inv = self.active()?.clone();
        let node = exp.node(&inv.path)?.clone();
        Some((exp, policy, inv, node))
    }

    /// The bound plan of a fan_out/integrate invocation: its seq and task ids
    /// in `task_id` order (the spawn and the integration order; INV-2).
    fn bound_plan(&self, inv: &Invocation) -> Option<(Seq, Vec<String>)> {
        let seq = self.bound_of(inv, "plan.validated");
        let Payload::PlanValidated(p) = &self.records.iter().find(|r| r.seq == seq)?.payload else {
            return None;
        };
        let mut tasks: Vec<String> = p.tasks.iter().map(|t| t.task_id.clone()).collect();
        crate::sort::ord(&mut tasks);
        tasks.dedup();
        Some((seq, tasks))
    }

    fn of_task<'a>(
        &'a self,
        task: &'a str,
        after: Seq,
    ) -> impl DoubleEndedIterator<Item = &'a Record> + 'a {
        self.records
            .iter()
            .filter(move |r| r.seq > after && r.task.as_deref() == Some(task))
    }

    fn next_attempt(&self, task: &str) -> u64 {
        self.latest_attempt.get(task).copied().unwrap_or(0) + 1
    }

    /// The attempt of a launched generation of `task` without the quiescent
    /// stop receipt of its original supervisor — the only stop there is
    /// (§3.7; PID liveness is none) — if one exists.
    fn running_generation(&self, task: &str) -> Option<u64> {
        let (mut launched, mut stopped) = (BTreeSet::new(), BTreeSet::new());
        for r in self
            .records
            .iter()
            .filter(|r| r.task.as_deref() == Some(task))
        {
            match &r.payload {
                Payload::ManagedAllocated(a) => {
                    if !managed_unstarted_retired(&self.records, task, a.attempt)
                        && !managed_pause_cancelled_retired(&self.records, task, a.attempt)
                    {
                        launched.insert(a.attempt);
                    }
                }
                Payload::ManagedStopped(s) if s.quiescent => {
                    stopped.insert(s.attempt);
                }
                _ => {}
            }
        }
        launched.difference(&stopped).next().copied()
    }

    /// Whether `(task, attempt)` has its original supervisor's quiescent stop
    /// receipt (§3.7: the only stop there is).
    fn stopped_quiescent(&self, task: Option<&str>, attempt: u64) -> bool {
        self.records.iter().any(|r| {
            r.task.as_deref() == task
                && matches!(&r.payload, Payload::ManagedStopped(s) if s.attempt == attempt && s.quiescent)
        })
    }

    /// The seq of the plan rev a task's current instance belongs to (proposal
    /// parallel-fanout §10.3 decision 1, R11 §5.4 D-R11): a plan rev opened by
    /// a SPEC revision (`cause: revision` bound to a newer SPEC rev than the
    /// rev it names) keeps the instance — attempts, publication, evidence — of
    /// a task whose definition did not change (`unchanged_from_rev`, followed
    /// back). Every other plan rev (the first, a rework round, a plan revision
    /// of the same SPEC rev) gives every task a new instance, as before.
    fn task_base(&self, plan_seq: Seq, task: &str) -> Seq {
        let plans: Vec<(Seq, &crate::record::PlanValidated)> = self
            .records
            .iter()
            .filter(|r| r.seq <= plan_seq)
            .filter_map(|r| match &r.payload {
                Payload::PlanValidated(p) => Some((r.seq, p)),
                _ => None,
            })
            .collect();
        let Some(mut at) = plans.iter().rposition(|(seq, _)| *seq == plan_seq) else {
            return plan_seq;
        };
        loop {
            let (seq, plan) = plans[at];
            let named = plan
                .tasks
                .iter()
                .find(|t| t.task_id == task)
                .and_then(|t| t.unchanged_from_rev)
                .and_then(|rev| plans[..at].iter().rposition(|(_, p)| p.rev == rev));
            match named {
                Some(from)
                    if plan.cause == crate::record::PlanCause::Revision
                        && plan.spec_rev > plans[from].1.spec_rev =>
                {
                    at = from;
                }
                _ => return seq,
            }
        }
    }

    /// Whether a branch generation launched at `launched` (the seq of its
    /// `managed.allocated`) is still its task's current work (decision 1):
    /// `Some(true)` with no plan or SPEC revision since, or when the latest
    /// plan — bound to the latest SPEC rev — keeps the task's instance from
    /// before the launch; `Some(false)` when its task got a new instance;
    /// `None` while a confirmed SPEC rev has no plan yet (decided once it has).
    pub fn generation_kept(&self, task: &str, launched: Seq) -> Option<bool> {
        let revised = self.records.iter().any(|r| {
            r.seq > launched
                && matches!(
                    r.payload,
                    Payload::PlanValidated(_) | Payload::SpecDeltaConfirmed(_)
                )
        });
        if !revised {
            return Some(true);
        }
        let (seq, plan) = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::PlanValidated(p) => Some((r.seq, p)),
            _ => None,
        })?;
        if Some(plan.spec_rev) != spec_latest(&self.records).map(|(rev, _)| rev) {
            return None;
        }
        Some(self.task_base(seq, task) < launched)
    }

    /// The running branch generations a SPEC revision replaced (decision 2):
    /// a rotation the active fan_out defers (INV-4) whose generation was
    /// launched before the latest confirmed SPEC rev. `continue` cancels each
    /// (`attempt.cancelled`, then the stop request to its original
    /// supervisor) and asks again until the stop receipt is recorded; the
    /// task's new attempt waits for that receipt.
    pub fn cancel_due(&self) -> Vec<(String, u64)> {
        let Some(confirmed) = latest_seq(&self.records, |p| {
            matches!(p, Payload::SpecDeltaConfirmed(_))
        }) else {
            return Vec::new();
        };
        self.deferred_rotations()
            .into_iter()
            .filter(|(task, n)| {
                self.records.iter().any(|r| {
                    r.seq < confirmed
                        && r.task.as_deref() == Some(task.as_str())
                        && matches!(&r.payload, Payload::ManagedAllocated(a) if a.attempt == *n)
                })
            })
            .collect()
    }

    /// Whether the integration workspace is the controller's: a `fan_out`
    /// invocation was entered (proposal parallel-fanout §3.7).
    pub fn fanned_out(&self) -> bool {
        self.fanned_out_before(Seq::MAX)
    }

    /// Retries a branch used in this plan rev (failed generations and
    /// integration conflicts; `policy.max_attempts` bounds them, §3.5).
    fn retries(&self, task: &str, plan_seq: Seq) -> u32 {
        self.of_task(task, plan_seq)
            .filter(|r| matches!(&r.payload, Payload::AttemptReserved(a) if a.cause == AttemptCause::Retry))
            .count() as u32
    }

    /// The latest candidate `task` published after `after`.
    pub fn published(&self, task: &str, after: Seq) -> Option<Published> {
        self.of_task(task, after)
            .rev()
            .find_map(|r| match &r.payload {
                Payload::TaskPublished(p) => Some(Published {
                    seq: r.seq,
                    task: task.to_owned(),
                    attempt: p.attempt,
                    candidate: p.candidate.clone(),
                    tree_hash: p.tree_hash.clone(),
                    base_oid: p.base_oid.clone(),
                    changed_paths: p.changed_paths.clone(),
                    truncated: p.changed_paths_truncated,
                }),
                _ => None,
            })
    }

    /// The integration heads the ledger records: the int HEAD the first
    /// fan_out started from, then, in ledger order, every `integration.merged`
    /// result (a branch's merge or the controller's SPEC commit, decision 4)
    /// and every survey report commit the controller's findings probe bound
    /// after that (`orchestrate@1`: the probe judged it against the head
    /// before it — report and SPEC artifact only, proposal orchestrate-mode §2).
    pub fn int_chain(&self) -> Vec<String> {
        let Some(exp) = self.graph() else {
            return Vec::new();
        };
        let first = self
            .invocations
            .iter()
            .find(|i| exp.node(&i.path).is_some_and(|n| n.kind == Kind::FanOut))
            .map(|i| i.entered);
        let Some(first) = first else {
            return Vec::new();
        };
        let base = self
            .records
            .iter()
            .rev()
            .filter(|r| r.seq < first)
            .find_map(|r| match &r.payload {
                Payload::EvidenceTree(t) => Some(t.sha.clone()),
                _ => None,
            })
            .or_else(|| {
                self.records.iter().find_map(|r| match &r.payload {
                    Payload::WsAllocated(w) if w.kind == crate::record::WsKind::Integration => {
                        Some(w.base_oid.clone())
                    }
                    _ => None,
                })
            });
        let mut chain: Vec<String> = base.into_iter().collect();
        for r in &self.records {
            match &r.payload {
                Payload::IntegrationMerged(m) => chain.push(m.sha.clone()),
                Payload::EvidenceFindings(f)
                    if r.seq > first
                        && f.unbound.is_empty()
                        && f.sha256.is_some()
                        && chain.last() != Some(&f.sha) =>
                {
                    chain.push(f.sha.clone());
                }
                _ => {}
            }
        }
        chain
    }

    /// `int_moved` (§3.7): the latest observation of the integration
    /// workspace is not the recorded int HEAD, clean. While integrating, a
    /// merge recorded after that observation, or the one recorded merge not
    /// yet moved or checked out, is the controller's own pending step. The
    /// latter is only ever a CLEAN observation of the previous head: the
    /// observer describes a workspace whose content is exactly the previous
    /// head's tree (a recorded step whose ref has not moved, or moved and
    /// not yet checked out) as that commit, clean. A dirty observation (a
    /// user's bytes in the workspace) is no pending step of the controller's
    /// and blocks; it ends when the bytes are gone.
    fn int_moved(&self, integrating: bool) -> Option<Blocked> {
        let chain = self.int_chain();
        let expected = chain.last()?;
        let (seq, sha, clean) = self.records.iter().rev().find_map(|r| match &r.payload {
            Payload::EvidenceTree(t) => Some((r.seq, t.sha.clone(), t.clean)),
            _ => None,
        })?;
        if sha == *expected && clean {
            return None;
        }
        if integrating {
            let merged = latest_seq(&self.records, |p| {
                matches!(p, Payload::IntegrationMerged(_))
            });
            let previous = chain.len().checked_sub(2).map(|i| &chain[i]);
            if merged.is_some_and(|m| m > seq)
                || (merged.is_some() && clean && previous == Some(&sha))
            {
                return None;
            }
        }
        Some(Blocked::IntMoved)
    }

    fn fan_out_step(
        &self,
        exp: &Expanded,
        policy: &Policy,
        inv: &Invocation,
        node: &graph::Node,
    ) -> Step {
        let Some(sub) = exp.subgraph_of(&node.name) else {
            return Step::Block(Blocked::BundleInvalid);
        };
        let Some((plan_seq, tasks)) = self.bound_plan(inv) else {
            return Step::Block(Blocked::BundleInvalid);
        };
        if let Some(moved) = self.int_moved(false) {
            return Step::Block(moved);
        }
        let fuel = policy
            .limits
            .max_node_invocations
            .map_or_else(|| exp.fuel_bound(&policy.limits), u64::from);
        let (mut blocked, mut act, mut spawn, mut exits) = (None, None, false, Vec::new());
        for task in &tasks {
            match self.instance(sub, policy, inv, &node.name, plan_seq, task, fuel) {
                Inst::Exited(seq) => exits.push(seq),
                Inst::Blocked(b) => {
                    blocked.get_or_insert(b);
                }
                Inst::Act(d, e) => {
                    act.get_or_insert((d, e));
                }
                Inst::Spawn => spawn = true,
                Inst::Running | Inst::Deferred(_) => {}
            }
        }
        // An instance's block is the run's (§3.3): running generations go on,
        // no new spawn starts.
        if let Some(b) = blocked {
            return Step::Block(b);
        }
        // join is all: every instance at its exit (never the first one).
        if exits.len() == tasks.len() {
            return Step::Emit {
                key: "joined",
                facts: exits,
                adopted: Vec::new(),
                spec_checked: None,
            };
        }
        if let Some((decision, effect)) = act {
            return Step::Need(decision, effect);
        }
        if spawn {
            // The launch reserves under the run lock (§16.3): once the
            // allowance cannot admit one more launch, no branch spawns.
            if let Err(b) =
                crate::budget::admission(&self.records, policy.limits.controller_budget.as_ref(), 1)
            {
                return Step::Block(b);
            }
            return Step::Need(Decision::Spawn, Effect::None);
        }
        // Every remaining generation is launched and not yet resolved.
        Step::Block(Blocked::UnknownUnresolved)
    }

    #[allow(clippy::too_many_arguments)]
    fn instance(
        &self,
        sub: &Expanded,
        policy: &Policy,
        fan: &Invocation,
        fan_name: &str,
        plan_seq: Seq,
        task: &str,
        fuel: u64,
    ) -> Inst {
        // The plan rev this task's instance belongs to (decision 1).
        let plan_seq = self.task_base(plan_seq, task);
        let list: Vec<&Invocation> = self
            .instances
            .get(task)
            .map(|v| v.iter().filter(|i| i.entered > plan_seq).collect())
            .unwrap_or_default();
        let enter = |cause: crate::record::EntryCause| -> Inst {
            if self.count() as u64 + 1 > fuel {
                return Inst::Blocked(Blocked::GraphFuel);
            }
            let to = format!("{fan_name}[{task}]/{}", sub.graph.entry);
            let kind = sub
                .graph
                .node(&sub.graph.entry)
                .map_or("agent_step", |n| n.kind.name());
            Inst::Act(
                Decision::Advance {
                    node: fan_name.to_owned(),
                    key: "instance".into(),
                    to: to.clone(),
                },
                Effect::Enter {
                    task: task.to_owned(),
                    invocation: format!("i{}", self.count() + 1),
                    path: to,
                    kind: kind.to_owned(),
                    cause,
                    inputs: fan.inputs.clone(),
                },
            )
        };
        let Some(start) = list.iter().rposition(|i| i.via.is_none()) else {
            return enter(crate::record::EntryCause::Instance(fan.entered));
        };
        let run = &list[start..];
        let first = run[0];
        // An integration conflict of this instance's candidate: only this
        // branch runs again, as a retry from the current int HEAD (§3.3).
        if self
            .of_task(task, first.entered)
            .any(|r| matches!(r.payload, Payload::IntegrationConflict(_)))
        {
            if self.retries(task, plan_seq) >= policy.limits.max_attempts {
                return Inst::Blocked(Blocked::AttemptCap);
            }
            return enter(crate::record::EntryCause::Retry(self.next_attempt(task)));
        }
        let active = run[run.len() - 1];
        let Some((_, _, name)) = graph::instance_path(&active.path) else {
            return Inst::Blocked(Blocked::BundleInvalid);
        };
        let Some(node) = sub.graph.node(name) else {
            return Inst::Blocked(Blocked::BundleInvalid);
        };
        match node.kind {
            Kind::AgentStep => {
                self.instance_work(sub, policy, fan, active, first, plan_seq, task, fuel)
            }
            Kind::Verify => self.instance_verify(sub, policy, fan, active, plan_seq, task, fuel),
            Kind::Exit => self
                .of_task(task, first.entered)
                .filter(|r| r.seq < active.entered)
                .rev()
                .find(|r| matches!(r.payload, Payload::TaskEvidenced(_)))
                .map_or(Inst::Blocked(Blocked::BundleInvalid), |r| {
                    Inst::Exited(r.seq)
                }),
            _ => Inst::Blocked(Blocked::BundleInvalid),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn instance_work(
        &self,
        sub: &Expanded,
        policy: &Policy,
        fan: &Invocation,
        active: &Invocation,
        first: &Invocation,
        plan_seq: Seq,
        task: &str,
        fuel: u64,
    ) -> Inst {
        let reserve = |cause: AttemptCause| -> Inst {
            if cause == AttemptCause::Retry
                && self.retries(task, plan_seq) >= policy.limits.max_attempts
            {
                return Inst::Blocked(Blocked::AttemptCap);
            }
            // INV-4 (design §4.3): no new attempt of a task while an earlier
            // generation of it runs. Only a revision taken during the fan-out
            // leaves one running (a plan or SPEC revision gives the next
            // fan_out a new instance of the same task id): its rotation waits
            // for the stop receipt of that generation's supervisor.
            if let Some(running) = self.running_generation(task) {
                return Inst::Deferred(running);
            }
            Inst::Act(
                Decision::Spawn,
                Effect::Reserve {
                    task: task.to_owned(),
                    attempt: self.next_attempt(task),
                    cause,
                    invocation: active.id.clone(),
                },
            )
        };
        let latest = self
            .of_task(task, active.entered)
            .rev()
            .find_map(|r| match &r.payload {
                Payload::AttemptReserved(a) => Some((r.seq, a.attempt)),
                _ => None,
            });
        let Some((reserved, n)) = latest else {
            // The first reservation of an instance a conflict re-entered is
            // that retry; any other work invocation starts an attempt.
            let retried = active.id == first.id
                && self.records.iter().any(|r| {
                    r.seq == first.entered
                        && matches!(&r.payload, Payload::NodeEntered(e)
                            if matches!(e.cause, crate::record::EntryCause::Retry(_)))
                });
            return reserve(if retried {
                AttemptCause::Retry
            } else {
                AttemptCause::Initial
            });
        };
        let mine = || {
            self.of_task(task, reserved)
                .filter(move |r| r.attempt == Some(n))
        };
        if let Some(p) = mine().find_map(|r| match &r.payload {
            Payload::TaskPublished(_) => Some(r.seq),
            _ => None,
        }) {
            return self.instance_edge(
                sub,
                policy,
                fan,
                active,
                task,
                "exited",
                vec![p],
                None,
                plan_seq,
                fuel,
            );
        }
        if mine().any(|r| matches!(r.payload, Payload::TaskFailed(_))) {
            // The stop receipt came first (INV-4): a new generation retries.
            return reserve(AttemptCause::Retry);
        }
        if self.records.iter().any(
            |r| matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == task && c.attempt == n),
        ) {
            return Inst::Blocked(Blocked::UnknownUnresolved);
        }
        // A worker's non-consuming provider error closed this generation
        // alone (proposal parallel-fanout §10.5): no retry, no new attempt.
        if mine().any(|r| {
            matches!(&r.payload, Payload::TaskUnknown(u) if u.reason == UnknownReason::ProviderError)
        }) {
            return Inst::Blocked(Blocked::UnknownUnresolved);
        }
        if !mine().any(|r| matches!(r.payload, Payload::ManagedAllocated(_))) {
            return Inst::Spawn;
        }
        match mine().find_map(|r| match &r.payload {
            Payload::ManagedStopped(s) => Some(s.quiescent),
            _ => None,
        }) {
            // No stop receipt from the original supervisor is never a stop.
            None | Some(true) => Inst::Running,
            Some(false) => Inst::Blocked(Blocked::UnknownUnresolved),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn instance_verify(
        &self,
        sub: &Expanded,
        policy: &Policy,
        fan: &Invocation,
        active: &Invocation,
        plan_seq: Seq,
        task: &str,
        fuel: u64,
    ) -> Inst {
        let Some(p) = self
            .published(task, plan_seq)
            .filter(|p| p.seq < active.entered)
        else {
            return Inst::Blocked(Blocked::BundleInvalid);
        };
        // The task-scope receipts of exactly this candidate and tree (INV-5).
        type LatestVerify<'a> = (Option<&'a str>, (Seq, VerifyResult, Option<String>));
        let mut latest: Vec<LatestVerify<'_>> = Vec::new();
        for r in self.records.iter().filter(|r| r.seq > p.seq) {
            if let Payload::EvidenceVerify(v) = &r.payload
                && v.sha == p.candidate
                && v.tree_hash == p.tree_hash
            {
                let key = v.stack_id.as_deref();
                let val = (r.seq, v.result, v.reason.clone());
                if let Some(entry) = latest.iter_mut().find(|(k, _)| *k == key) {
                    entry.1 = val;
                } else {
                    latest.push((key, val));
                }
            }
        }
        let stacks = affected(
            &policy.stacks,
            &p.changed_paths,
            p.truncated,
            policy.verify_stacks,
        );
        // No pinned gate, no receipt: a branch is never evidenced without one.
        if stacks.is_empty() {
            return Inst::Blocked(Blocked::GateUnavailable);
        }
        let (mut pending, mut keys, mut receipts, mut held) =
            (Vec::new(), BTreeSet::new(), Vec::new(), None);
        for id in stacks {
            let own = latest
                .iter()
                .find(|(k, _)| *k == Some(id.as_str()))
                .map(|(_, v)| v);
            let any = latest.iter().find(|(k, _)| k.is_none()).map(|(_, v)| v);
            let found = match (own, any) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            match found {
                None | Some((_, VerifyResult::Incomplete, _)) => pending.push(id),
                Some((seq, VerifyResult::Green, _)) => {
                    keys.insert("green");
                    receipts.push(*seq);
                }
                Some((seq, VerifyResult::Fail, _)) => {
                    keys.insert("fail");
                    receipts.push(*seq);
                }
                Some((seq, VerifyResult::Error, _)) => {
                    keys.insert("error");
                    receipts.push(*seq);
                }
                Some((_, VerifyResult::Invalid, reason))
                    if reason.as_deref() == Some("metadata_changed") =>
                {
                    held.get_or_insert(Blocked::RepoMetadataTampered);
                }
                Some((_, VerifyResult::Unavailable, _)) => {
                    held.get_or_insert(Blocked::GateUnavailable);
                }
                Some((_, VerifyResult::Invalid, _)) => {
                    held.get_or_insert(Blocked::VerifyInvalid);
                }
            }
        }
        if let Some(b) = held {
            return Inst::Blocked(b);
        }
        // An environment error is the declared `@blocked`, consuming nothing.
        let key = if keys.contains("error") {
            "error"
        } else if !pending.is_empty() {
            return Inst::Act(
                Decision::Verify {
                    sha: p.candidate.clone(),
                    stacks: pending,
                },
                Effect::None,
            );
        } else if keys.contains("fail") {
            "fail"
        } else {
            "green"
        };
        let evidenced = (key == "green").then(|| (p.candidate.clone(), p.attempt));
        self.instance_edge(
            sub, policy, fan, active, task, key, receipts, evidenced, plan_seq, fuel,
        )
    }

    /// Take the subgraph edge `(active, key)` of one instance: `@blocked` is
    /// the run's `graph_declared{<instance path>, key}`, a rework edge counts
    /// this instance's own rounds (P8: never another branch's).
    #[allow(clippy::too_many_arguments)]
    fn instance_edge(
        &self,
        sub: &Expanded,
        policy: &Policy,
        fan: &Invocation,
        active: &Invocation,
        task: &str,
        key: &str,
        facts: Vec<Seq>,
        evidenced: Option<(String, u64)>,
        plan_seq: Seq,
        fuel: u64,
    ) -> Inst {
        let Some((fan_name, _, name)) = graph::instance_path(&active.path) else {
            return Inst::Blocked(Blocked::BundleInvalid);
        };
        let Some(edge) = sub.edge(name, key) else {
            return Inst::Blocked(Blocked::BundleInvalid);
        };
        if edge.to == BLOCKED {
            return Inst::Blocked(Blocked::GraphDeclared {
                node: active.path.clone(),
                key: key.to_owned(),
            });
        }
        let path = |n: &str| format!("{fan_name}[{task}]/{n}");
        let mut round = None;
        let collector = edge.collector.as_deref().map(path);
        if edge.class == Class::Rework {
            let mine = collector.clone().unwrap_or_default();
            let taken = self
                .records
                .iter()
                .filter(|r| r.seq > plan_seq)
                .filter(|r| {
                    matches!(&r.payload, Payload::EdgeTaken(e)
                    if e.class == crate::record::EdgeClass::Rework
                        && e.collector.as_deref() == Some(mine.as_str()))
                })
                .count() as u64;
            let max = edge
                .collector
                .as_deref()
                .and_then(|c| sub.graph.node(c))
                .and_then(|c| c.rounds_max.as_ref())
                .and_then(|r| r.resolve(&policy.limits))
                .unwrap_or(0);
            if taken + 1 > max {
                return Inst::Blocked(Blocked::ReworkCap);
            }
            round = Some(taken + 1);
        }
        if self.count() as u64 + 1 > fuel {
            return Inst::Blocked(Blocked::GraphFuel);
        }
        let to = path(&edge.to);
        Inst::Act(
            Decision::Advance {
                node: active.path.clone(),
                key: key.to_owned(),
                to: to.clone(),
            },
            Effect::Edge {
                edge: EdgePlan {
                    from_invocation: active.id.clone(),
                    from_path: active.path.clone(),
                    key: key.to_owned(),
                    facts,
                    to_path: to,
                    to_invocation: format!("i{}", self.count() + 1),
                    class: edge.class,
                    collector,
                    round,
                    revision: None,
                    inputs: fan.inputs.clone(),
                    task: Some(task.to_owned()),
                },
                spec_checked: None,
                adopted: Vec::new(),
                evidenced,
            },
        )
    }

    fn integrate_step(&self, _policy: &Policy, inv: &Invocation) -> Step {
        let Some((plan_seq, tasks)) = self.bound_plan(inv) else {
            return Step::Block(Blocked::BundleInvalid);
        };
        if let Some(moved) = self.int_moved(true) {
            return Step::Block(moved);
        }
        // A recorded merge not yet moved, checked out or observed is the
        // controller's own pending step: never `merged` before the int ws
        // is observed clean at the recorded head.
        let chain = self.int_chain();
        let at_head = self
            .records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::EvidenceTree(t) => Some((r.seq, t.sha.clone(), t.clean)),
                _ => None,
            })
            .is_some_and(|(seq, sha, clean)| {
                clean
                    && chain.last() == Some(&sha)
                    && latest_seq(&self.records, |p| {
                        matches!(p, Payload::IntegrationMerged(_))
                    })
                    .is_none_or(|m| m < seq)
            });
        if !at_head {
            return Step::Need(Decision::Merge, Effect::None);
        }
        let mut merged = Vec::new();
        for task in &tasks {
            let plan_seq = self.task_base(plan_seq, task);
            let Some(attempt) = self
                .of_task(task, plan_seq)
                .rev()
                .find_map(|r| match r.payload {
                    Payload::TaskEvidenced(_) => r.attempt,
                    _ => None,
                })
            else {
                return Step::Block(Blocked::BundleInvalid);
            };
            let mine = |after: Seq| {
                self.of_task(task, after)
                    .filter(move |r| r.attempt == Some(attempt))
            };
            if let Some(m) =
                mine(plan_seq).find(|r| matches!(r.payload, Payload::IntegrationMerged(_)))
            {
                merged.push(m.seq);
                continue;
            }
            if let Some(c) =
                mine(inv.entered).find(|r| matches!(r.payload, Payload::IntegrationConflict(_)))
            {
                return Step::Emit {
                    key: "conflict",
                    facts: vec![c.seq],
                    adopted: Vec::new(),
                    spec_checked: None,
                };
            }
            return Step::Need(Decision::Merge, Effect::None);
        }
        Step::Emit {
            key: "merged",
            facts: merged,
            adopted: Vec::new(),
            spec_checked: None,
        }
    }

    /// The integration `continue` carries out now (`None` unless the active
    /// node is an `integrate` that needs it).
    pub fn integrate_job(&self) -> Option<IntegrateJob> {
        let (exp, _, inv, node) = self.fan_out_active()?;
        if node.kind != Kind::Integrate {
            return None;
        }
        let _ = exp;
        let (plan_seq, tasks) = self.bound_plan(&inv)?;
        let chain = self.int_chain();
        let mut next = None;
        for task in &tasks {
            let plan_seq = self.task_base(plan_seq, task);
            let (attempt, sha) =
                self.of_task(task, plan_seq)
                    .rev()
                    .find_map(|r| match &r.payload {
                        Payload::TaskEvidenced(e) => Some((r.attempt?, e.sha.clone())),
                        _ => None,
                    })?;
            let done = self.of_task(task, plan_seq).any(|r| {
                r.attempt == Some(attempt)
                    && matches!(
                        r.payload,
                        Payload::IntegrationMerged(_) | Payload::IntegrationConflict(_)
                    )
                    && (matches!(r.payload, Payload::IntegrationMerged(_)) || r.seq > inv.entered)
            });
            if done {
                continue;
            }
            let base = self
                .published(task, plan_seq)
                .filter(|p| p.attempt == attempt)?
                .base_oid;
            next = Some((task.clone(), attempt, sha, base));
            break;
        }
        Some(IntegrateJob { chain, next })
    }

    /// The task-scope verify `continue` runs now: the first instance (in
    /// `task_id` order) at its verify node with a stack to (re)run.
    pub fn task_verify_job(&self) -> Option<TaskVerifyJob> {
        let (exp, policy, inv, node) = self.fan_out_active()?;
        if node.kind != Kind::FanOut {
            return None;
        }
        let (bound, tasks) = self.bound_plan(&inv)?;
        for task in &tasks {
            let plan_seq = self.task_base(bound, task);
            let Some(active) = self.instances.get(task).and_then(|v| v.last()) else {
                continue;
            };
            if active.entered <= plan_seq
                || graph::instance_path(&active.path)
                    .map(|(_, _, n)| n)
                    .and_then(|n| exp.subgraph_of(&node.name)?.graph.node(n))
                    .is_none_or(|n| n.kind != Kind::Verify)
            {
                continue;
            }
            let Some(p) = self
                .published(task, plan_seq)
                .filter(|p| p.seq < active.entered)
            else {
                continue;
            };
            let stacks = affected(
                &policy.stacks,
                &p.changed_paths,
                p.truncated,
                policy.verify_stacks,
            );
            let settled = |id: &String| {
                self.records
                    .iter()
                    .rev()
                    .filter(|r| r.seq > p.seq)
                    .find_map(|r| match &r.payload {
                        Payload::EvidenceVerify(v)
                            if v.sha == p.candidate
                                && v.tree_hash == p.tree_hash
                                && (v.stack_id.as_ref() == Some(id) || v.stack_id.is_none()) =>
                        {
                            Some(matches!(v.result, VerifyResult::Green | VerifyResult::Fail))
                        }
                        _ => None,
                    })
                    == Some(true)
            };
            let open: Vec<String> = stacks.into_iter().filter(|id| !settled(id)).collect();
            if !open.is_empty() {
                return Some((task.clone(), p.attempt, p.candidate, open));
            }
        }
        None
    }

    /// The instance work invocation and reserved attempt a managed launch of
    /// `task` may use now: `(invocation, attempt)` (the run Decision is
    /// `spawn` and this instance waits for exactly that launch).
    pub fn instance_spawn(&self, task: &str) -> Option<(String, u64)> {
        // The run's own blocks first (terminal, observations, revisions):
        // the fan_out node must be the one deciding.
        let (exp, policy, inv, node) = self.fan_out_active()?;
        if node.kind != Kind::FanOut {
            return None;
        }
        match self.decide() {
            Decision::Spawn | Decision::Advance { .. } | Decision::Verify { .. } => {}
            Decision::Blocked(Blocked::UnknownUnresolved) => {}
            _ => return None,
        }
        let sub = exp.subgraph_of(&node.name)?;
        let (plan_seq, tasks) = self.bound_plan(&inv)?;
        if !tasks.iter().any(|t| t == task) || self.int_moved(false).is_some() {
            return None;
        }
        let fuel = exp.fuel_bound(&policy.limits);
        // Another branch's pending controller step (an edge, a verify) does
        // not hold this one back; any branch's block does (§3.3).
        let mut mine = None;
        for t in &tasks {
            match self.instance(sub, &policy, &inv, &node.name, plan_seq, t, fuel) {
                Inst::Blocked(_) => return None,
                state if t == task => mine = Some(state),
                _ => {}
            }
        }
        if !matches!(mine, Some(Inst::Spawn))
            || crate::budget::admission(&self.records, policy.limits.controller_budget.as_ref(), 1)
                .is_err()
        {
            return None;
        }
        let active = self.instances.get(task)?.last()?;
        let attempt = self
            .of_task(task, active.entered)
            .rev()
            .find_map(|r| match &r.payload {
                Payload::AttemptReserved(a) => Some(a.attempt),
                _ => None,
            })?;
        Some((active.id.clone(), attempt))
    }

    /// The tasks whose instance waits for a managed launch now, in
    /// `task_id` order (the scheduler's spawn order, §3.2).
    pub fn spawnable(&self) -> Vec<String> {
        let Some((_, _, inv, node)) = self.fan_out_active() else {
            return Vec::new();
        };
        if node.kind != Kind::FanOut {
            return Vec::new();
        }
        let Some((_, tasks)) = self.bound_plan(&inv) else {
            return Vec::new();
        };
        tasks
            .into_iter()
            .filter(|t| self.instance_spawn(t).is_some())
            .collect()
    }

    /// The fold with `task`'s current instance invocation as the active one
    /// (the managed worker's render reads the instance node, its prompt and
    /// its rounds; nothing else changes).
    pub fn instance_view(&self, task: &str) -> Option<State> {
        let active = self.instances.get(task)?.last()?.clone();
        let mut view = self.clone();
        view.invocations.push(active);
        Some(view)
    }

    /// The bound plan's task ids of the active fan_out/integrate invocation.
    pub fn plan_tasks(&self) -> Vec<String> {
        self.active()
            .and_then(|inv| self.bound_plan(inv))
            .map(|(_, t)| t)
            .unwrap_or_default()
    }

    /// The task whose instance blocks the run now (first in `task_id` order).
    pub fn blocked_task(&self) -> Option<String> {
        let (exp, policy, inv, node) = self.fan_out_active()?;
        if node.kind != Kind::FanOut {
            return None;
        }
        let sub = exp.subgraph_of(&node.name)?;
        let (plan_seq, tasks) = self.bound_plan(&inv)?;
        let fuel = exp.fuel_bound(&policy.limits);
        tasks.into_iter().find(|t| {
            matches!(
                self.instance(sub, &policy, &inv, &node.name, plan_seq, t, fuel),
                Inst::Blocked(_)
            )
        })
    }

    /// The branch rotations the active fan_out defers now (INV-4), in
    /// `task_id` order: `(task, the attempt still running)` for each instance
    /// whose new attempt waits until an earlier generation of its task stops.
    pub fn deferred_rotations(&self) -> Vec<(String, u64)> {
        let Some((exp, policy, inv, node)) = self.fan_out_active() else {
            return Vec::new();
        };
        let (Some(sub), Some((plan_seq, tasks))) =
            (exp.subgraph_of(&node.name), self.bound_plan(&inv))
        else {
            return Vec::new();
        };
        if node.kind != Kind::FanOut {
            return Vec::new();
        }
        let fuel = exp.fuel_bound(&policy.limits);
        tasks
            .into_iter()
            .filter_map(|t| {
                match self.instance(sub, &policy, &inv, &node.name, plan_seq, &t, fuel) {
                    Inst::Deferred(n) => Some((t, n)),
                    _ => None,
                }
            })
            .collect()
    }

    /// The branches whose latest generation a worker's non-consuming provider
    /// error closed as Unknown (proposal parallel-fanout §10.5), in `task_id`
    /// order: `(task, attempt, the first error's category)`.
    pub fn provider_closed(&self) -> Vec<(String, u64, ProviderCategory)> {
        // Judged by the task's current instance of the active fan_out, as
        // `instance()` finds it (the plan rev its task_base names, the last
        // instance start, its work node's latest reservation) — never by the
        // task id alone: a revision that changes the task gives it a new
        // instance, and the old generation is no longer this fan_out's.
        let Some((exp, _, inv, node)) = self.fan_out_active() else {
            return Vec::new();
        };
        if node.kind != Kind::FanOut {
            return Vec::new();
        }
        let (Some(sub), Some((plan_seq, tasks))) =
            (exp.subgraph_of(&node.name), self.bound_plan(&inv))
        else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for task in tasks {
            let base = self.task_base(plan_seq, &task);
            let list: Vec<&Invocation> = self
                .instances
                .get(&task)
                .map(|v| v.iter().filter(|i| i.entered > base).collect())
                .unwrap_or_default();
            let Some(start) = list.iter().rposition(|i| i.via.is_none()) else {
                continue;
            };
            let run = &list[start..];
            let first = run[0];
            // An integration conflict re-enters this branch for a retry.
            if self
                .of_task(&task, first.entered)
                .any(|r| matches!(r.payload, Payload::IntegrationConflict(_)))
            {
                continue;
            }
            let active = run[run.len() - 1];
            let works = graph::instance_path(&active.path)
                .and_then(|(_, _, name)| sub.graph.node(name))
                .is_some_and(|n| n.kind == Kind::AgentStep);
            if !works {
                continue;
            }
            let Some((reserved, attempt)) =
                self.of_task(&task, active.entered)
                    .rev()
                    .find_map(|r| match &r.payload {
                        Payload::AttemptReserved(a) => Some((r.seq, a.attempt)),
                        _ => None,
                    })
            else {
                continue;
            };
            let mine = || {
                self.of_task(&task, reserved)
                    .filter(move |r| r.attempt == Some(attempt))
            };
            let closed = mine().any(|r| {
                matches!(&r.payload, Payload::TaskUnknown(u) if u.reason == UnknownReason::ProviderError)
            });
            let resolved = mine().any(|r| {
                matches!(
                    r.payload,
                    Payload::TaskPublished(_) | Payload::TaskFailed(_)
                )
            });
            if !closed || resolved {
                continue;
            }
            let category = mine().find_map(|e| match &e.payload {
                Payload::ProviderError(p)
                    if p.kind == ProviderKind::Worker && p.provider_reported() =>
                {
                    Some(p.category)
                }
                _ => None,
            });
            out.push((task, attempt, category.unwrap_or(ProviderCategory::Unknown)));
        }
        out
    }

    /// Whether the active invocation is a `fan_out`.
    pub fn fanning_out(&self) -> bool {
        self.fan_out_active()
            .is_some_and(|(_, _, _, node)| node.kind == Kind::FanOut)
    }
}

/// The task of the run's session attempt: the task of its first
/// `attempt.reserved` (the one `start` reserves). In a graph with a fan_out it
/// is `_run`, a task id no plan task can take, and no slice's reservation is
/// ever the session's (proposal orchestrate-mode §3, unit brief O9); in every
/// other graph every attempt of the run is this task's.
pub fn session_task(records: &[Record]) -> Option<&str> {
    records.iter().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) => Some(a.task.as_str()),
        _ => None,
    })
}

/// The latest `attempt.reserved` of the session's task ([`session_task`]):
/// the attempt the run's host session holds now.
pub fn session_reserved(records: &[Record]) -> Option<&crate::record::AttemptReserved> {
    let task = session_task(records)?;
    records.iter().rev().find_map(|r| match &r.payload {
        Payload::AttemptReserved(a) if a.task == task => Some(a),
        _ => None,
    })
}

/// The task verify `continue` should run for `records`.
pub fn task_verify_job(records: &[Record]) -> Option<TaskVerifyJob> {
    fold(records).task_verify_job()
}

/// The integration `continue` should carry out for `records`.
pub fn integrate_job(records: &[Record]) -> Option<IntegrateJob> {
    fold(records).integrate_job()
}

/// The verify `continue` should run for `records` (see [`State::verify_job`]).
pub fn verify_job(records: &[Record]) -> Option<(String, Vec<String>)> {
    fold(records).verify_job()
}

pub fn verify_error_blocked(records: &[Record], decision: &Decision) -> bool {
    let Decision::Blocked(Blocked::GraphDeclared { node, key }) = decision else {
        return false;
    };
    key == "error"
        && graph::instance_path(node).is_none()
        && fold(records)
            .graph()
            .is_some_and(|exp| exp.node(node).is_some_and(|n| n.kind == Kind::Verify))
}

/// The `test_first` probe `continue` should run for `records` (see
/// [`State::test_first_job`]).
pub fn test_first_job(records: &[Record]) -> Option<(String, String)> {
    fold(records).test_first_job()
}

/// The `contract` probe `continue` should run for `records` (see
/// [`State::contract_job`]).
pub fn findings_job(records: &[Record]) -> Option<String> {
    fold(records).findings_job()
}

pub fn contract_job(records: &[Record]) -> Option<(String, String)> {
    fold(records).contract_job()
}

/// The Decision of a read ledger: the read error wins (damage is never
/// read as an empty or shorter run).
pub fn decide_read(read: &Read) -> Decision {
    match &read.error {
        Some(ReadError::Corrupt { .. }) => Decision::Blocked(Blocked::LedgerCorrupt),
        Some(ReadError::SchemaAhead { .. }) => Decision::Blocked(Blocked::SchemaAhead),
        None => fold(&read.ledger.records).decide(),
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

/// The plan of the edge an `edge.taken` record took, in the shape
/// [`EdgePlan`] compares (`facts`/`inputs` are audit data, not compared).
pub fn recorded_edge(record: &Record, from_path: &str) -> Option<EdgePlan> {
    let Payload::EdgeTaken(e) = &record.payload else {
        return None;
    };
    let class = match e.class {
        crate::record::EdgeClass::Forward => Class::Forward,
        crate::record::EdgeClass::Rework => Class::Rework,
        crate::record::EdgeClass::Retry => Class::Retry,
        crate::record::EdgeClass::Event => Class::Event,
        crate::record::EdgeClass::Revision => Class::Revision,
    };
    Some(EdgePlan {
        from_invocation: e.from_invocation.clone(),
        from_path: from_path.to_owned(),
        key: e.key.clone(),
        facts: e.facts.clone(),
        to_path: e.to_path.clone(),
        to_invocation: e.to_invocation.clone(),
        class,
        collector: e.collector.clone(),
        round: e.round,
        revision: e.revision,
        inputs: e.inputs.clone(),
        task: record.task.clone(),
    })
}

/// Whether two edges are the same transition (the replay comparison).
pub fn same_edge(a: &EdgePlan, b: &EdgePlan) -> bool {
    a.from_invocation == b.from_invocation
        && a.key == b.key
        && a.to_path == b.to_path
        && a.to_invocation == b.to_invocation
        && a.class == b.class
        && a.collector == b.collector
        && a.round == b.round
        && a.revision == b.revision
}

/// The `edge.taken` payload of a plan (kit version stamped by the caller).
pub fn edge_payload(plan: &EdgePlan, kit_version: &str) -> Value {
    let mut payload = serde_json::json!({
        "from_invocation": plan.from_invocation,
        "key": plan.key,
        "facts": plan.facts,
        "to_path": plan.to_path,
        "to_invocation": plan.to_invocation,
        "class": plan.class,
        "inputs": plan.inputs,
        "kit_version": kit_version,
    });
    if let Some(c) = &plan.collector {
        payload["collector"] = serde_json::json!(c);
    }
    if let Some(r) = plan.round {
        payload["round"] = serde_json::json!(r);
    }
    if let Some(k) = plan.revision {
        payload["revision"] = serde_json::json!(k);
    }
    payload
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
        ledger_with_managed_worker(extra, false)
    }

    fn ledger_with_managed_worker(extra: Vec<Map<String, Value>>, managed_worker: bool) -> Vec<u8> {
        let mut created = rec(
            "run.created",
            json!({
            "kit_version": "x", "render_format": "r", "pricing_digest": "d", "prompt_protocol_digest": "d",
            "providers": [], "host_compat": {"host": "claude", "registered": true, "roles": []},
            "enforcement": "none", "integration_base_oid": "a", "cost": {"coverage": "c"},
            "security_digest": "S"}),
        );
        if managed_worker {
            created.get_mut("payload").unwrap()["managed_worker"] = json!(true);
        }
        let limits = rec(
            "policy.pinned",
            json!({
            "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3, "max_plan_submissions": 5,
            "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
            "provider_retry": {"max": 3, "backoff_s": [1]}, "verify": {"rerun_on_fail": 1},
            "changed_paths_max": 10}),
        );
        let digest = graph::expand(&graph::core_stage1()).digest();
        let bundle = rec(
            "bundle.pinned",
            json!({
            "graph": {"id": "core-stage1", "version": 1, "digest_source": "d", "digest_expanded": digest,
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

    fn worker_error(call_id: &str) -> Map<String, Value> {
        let mut r = rec(
            "provider.error",
            json!({"call_id": call_id, "kind": "worker", "category": "rate_limit",
                   "observed_from": "result", "observed_at": "t"}),
        );
        r.insert("task".into(), json!("t1"));
        r.insert("attempt".into(), json!(1));
        r
    }

    fn worker_exited(cause: &str) -> Map<String, Value> {
        let mut r = rec(
            "worker.exited",
            json!({"exit_code": 0, "cause": cause, "compactions": 0,
                   "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}),
        );
        r.insert("task".into(), json!("t1"));
        r.insert("attempt".into(), json!(1));
        r
    }

    fn reviewer_error(call_id: &str, category: &str, observed_from: &str) -> Map<String, Value> {
        rec(
            "provider.error",
            json!({"call_id": call_id, "kind": "reviewer", "category": category,
                   "observed_from": observed_from, "observed_at": "t"}),
        )
    }

    fn retry_max(value: u64, effective: bool) -> Map<String, Value> {
        rec(
            "policy.override",
            json!({"key": "provider_retry.max", "value": value, "source": "user", "effective": effective}),
        )
    }

    fn outage(extra: Vec<Map<String, Value>>) -> Option<(ProviderCategory, Option<u64>, bool)> {
        match blocked(&ledger(extra)) {
            Some(Blocked::ProviderUnavailable {
                category,
                retry_after,
                exhausted,
            }) => Some((category, retry_after, exhausted)),
            _ => None,
        }
    }

    #[test]
    fn a_reviewer_login_failure_waits_for_a_person_and_an_outage_for_its_backoff() {
        use ProviderCategory as C;
        let person = Some((C::Auth, None, true));
        let auth = || reviewer_error("a", "auth", "result");
        let limited = || reviewer_error("b", "rate_limit", "stderr");
        assert_eq!(outage(vec![auth()]), person);
        assert_eq!(outage(vec![auth(), limited()]), person);
        assert_eq!(outage(vec![limited(), auth()]), person);
        assert_eq!(outage(vec![auth(), retry_max(5, false)]), person);
        assert_eq!(outage(vec![retry_max(5, true), auth()]), person);
        assert_eq!(
            outage(vec![auth(), retry_max(5, true)]),
            Some((C::Auth, Some(1), false))
        );
        for (category, seen) in [
            ("unknown", C::Unknown),
            ("rate_limit", C::RateLimit),
            ("server_error", C::ServerError),
            ("timeout", C::Timeout),
        ] {
            assert_eq!(
                outage(vec![reviewer_error("c", category, "result")]),
                Some((seen, Some(1), false))
            );
        }
        assert_eq!(
            outage(vec![reviewer_error("d", "auth", "api_retry")]),
            Some((C::Auth, Some(1), false))
        );
    }

    #[test]
    fn only_a_completed_worker_exit_resets_the_provider_error_counter() {
        // `completed` is a success observation of the failed call's slot
        // (§4.2, G-P1); any other cause (`unknown`, what a worker that exited
        // non-zero records) leaves the error standing. A worker the time limit
        // stopped that then exits 0 is recorded `unknown` by the product
        // (managed-timeout-exit0.md A1), so this reset does not apply to it.
        let decision = |extra: Vec<Map<String, Value>>| next(&ledger(extra), RUN);
        let unavailable = |extra: Vec<Map<String, Value>>| {
            matches!(
                decision(extra),
                Decision::Blocked(Blocked::ProviderUnavailable { .. })
            )
        };
        assert!(unavailable(vec![worker_error("c1")]));
        assert!(unavailable(vec![
            worker_error("c1"),
            worker_exited("unknown")
        ]));
        // The counter is reset: the Decision is the one of the ledger with no
        // provider error at all.
        assert_eq!(
            decision(vec![worker_error("c1"), worker_exited("completed")]),
            decision(vec![])
        );
    }

    /// The end records of a managed attempt the time limit stopped, which then
    /// exited 0 (managed-timeout-exit0.md): `managed.stopped{timed_out, exit 0}`
    /// and, since A1, `worker.exited{unknown}` — not `completed`.
    fn timed_out_stop(task: &str, invocation: &str) -> Vec<Map<String, Value>> {
        let task_rec = |kind: &str, payload: Value| {
            let mut r = rec(kind, payload);
            r.insert("task".into(), json!(task));
            r.insert("attempt".into(), json!(1));
            r
        };
        let mut error = worker_error("c1");
        error.insert("task".into(), json!(task));
        vec![
            task_rec(
                "managed.allocated",
                json!({"generation": 1, "invocation": invocation, "attempt": 1, "path": "/g",
                       "base_oid": "a", "task_ref": "refs/heads/af/r/x-a1/head",
                       "expected_integration": "a", "manifest_digest": "m"}),
            ),
            error,
            task_rec(
                "cost.call",
                json!({"call_id": "c1", "kind": "worker", "model_requested": null, "kit_version": "x",
                       "status": "observed", "attempt": 1, "node_invocation": invocation}),
            ),
            task_rec(
                "worker.exited",
                json!({"exit_code": 0, "cause": "unknown", "compactions": 0,
                       "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}),
            ),
            task_rec(
                "managed.stopped",
                json!({"generation": 1, "invocation": invocation, "attempt": 1, "quiescent": true,
                       "exit_code": 0, "signal": null, "interrupted": false, "timed_out": true,
                       "escaped": false, "output_truncated": false, "spawn_errno": null}),
            ),
        ]
    }

    #[test]
    fn a_timed_out_managed_stop_with_a_worker_error_is_unknown_unresolved_not_provider_unavailable()
    {
        // Single managed graph (no fan_out): the generation has no
        // `managed.applied`, so the run is `unknown_unresolved`. The worker's
        // non-consuming `provider.error` stands (`worker.exited` is
        // `unknown`, never the `completed` that resets it), but the
        // unresolved generation is judged first: never `provider_unavailable`
        // (managed-timeout-exit0.md §2).
        assert_eq!(
            blocked(&ledger(timed_out_stop("t1", "i1"))),
            Some(Blocked::UnknownUnresolved)
        );
    }

    fn tf_tree(sha: &str) -> Map<String, Value> {
        rec(
            "evidence.tree",
            json!({"sha": sha, "clean": true, "diff": {"base_oid": "a", "target_oid": sha},
                   "changed_paths": ["tests/t.py"], "changed_paths_digest": "d",
                   "changed_paths_truncated": false}),
        )
    }

    fn tf_evidence(invocation: &str, kind: &str, red: bool, green: &str) -> Map<String, Value> {
        let red = red.then(|| json!({"sha": "r", "closure_blobs": {}}));
        rec(
            "evidence.test_first",
            json!({"task": "t1", "node_invocation": invocation, "kind": kind, "test_ids": ["t"],
                   "closure_digest": "d", "baseline": {"sha": "a", "result": "absent"},
                   "red": red, "green": {"sha": green, "verify_seq": 1}}),
        )
    }

    fn tf_step(extra: Vec<Map<String, Value>>) -> Option<&'static str> {
        let read = read(&ledger(extra), RUN);
        assert!(read.error.is_none(), "{:?}", read.error);
        let state = fold(&read.ledger.records);
        let inv = Invocation {
            id: "i9".into(),
            path: "tf".into(),
            entered: 0,
            inputs: BTreeMap::new(),
            via: None,
        };
        match state.test_first_step(&inv) {
            Step::Emit { key, .. } => Some(key),
            Step::Wait(WaitOn::NoHandler) => None,
            _ => panic!("unexpected step"),
        }
    }

    #[test]
    fn test_first_takes_green_only_from_a_bound_controller_receipt() {
        // No controller receipt: no step (the probe runner is not wired, §32.14).
        assert_eq!(tf_step(vec![tf_tree("g")]), None);
        assert_eq!(
            tf_step(vec![tf_tree("g"), tf_evidence("i9", "new", true, "g")]),
            Some("green")
        );
        // `new` without RED, GREEN at another sha, another invocation's receipt.
        assert_eq!(
            tf_step(vec![tf_tree("g"), tf_evidence("i9", "new", false, "g")]),
            Some("missing")
        );
        assert_eq!(
            tf_step(vec![tf_tree("g"), tf_evidence("i9", "new", true, "x")]),
            Some("missing")
        );
        assert_eq!(
            tf_step(vec![tf_tree("g"), tf_evidence("i8", "new", true, "g")]),
            None
        );
        assert_eq!(
            tf_step(vec![tf_tree("g"), tf_evidence("i9", "repair", false, "g")]),
            Some("green")
        );
    }

    fn ct_evidence(invocation: &str, head: &str, broken: &[&str]) -> Map<String, Value> {
        rec(
            "evidence.contract",
            json!({"task": "t1", "node_invocation": invocation, "closure_digest": "d",
                   "base": {"sha": "a", "verify_seq": 1}, "head": {"sha": head, "verify_seq": 2},
                   "base_cases": 2, "cases_lost": 0, "broken": broken}),
        )
    }

    fn ct_step(extra: Vec<Map<String, Value>>) -> Option<&'static str> {
        let read = read(&ledger(extra), RUN);
        assert!(read.error.is_none(), "{:?}", read.error);
        let state = fold(&read.ledger.records);
        let inv = Invocation {
            id: "i9".into(),
            path: "contract".into(),
            entered: 0,
            inputs: BTreeMap::new(),
            via: None,
        };
        match state.contract_step(&inv) {
            Step::Emit { key, .. } => Some(key),
            Step::Wait(WaitOn::NoHandler) => None,
            _ => panic!("unexpected step"),
        }
    }

    /// Proposal refactor-contract-graph §3.2·§5: `held` only from a bound
    /// controller record with no broken condition at the latest tree.
    #[test]
    fn contract_holds_only_on_a_bound_unbroken_record_at_head() {
        // No controller record: no step (`continue` runs the probe).
        assert_eq!(ct_step(vec![tf_tree("g")]), None);
        assert_eq!(
            ct_step(vec![tf_tree("g"), ct_evidence("i9", "g", &[])]),
            Some("held")
        );
        // Every broken condition but a red base routes `broken`.
        for why in [
            "head_not_green",
            "no_base_cases",
            "cases_lost",
            "closure_changed",
            "nothing_outside_closure",
        ] {
            assert_eq!(
                ct_step(vec![tf_tree("g"), ct_evidence("i9", "g", &[why])]),
                Some("broken"),
                "{why}"
            );
        }
        assert_eq!(
            ct_step(vec![
                tf_tree("g"),
                ct_evidence("i9", "g", &["head_not_green", "cases_lost"])
            ]),
            Some("broken")
        );
        // A red base routes `base_red` (→ `@blocked`, decision 2026-11-10),
        // alone or with other conditions: work cannot make it hold.
        assert_eq!(
            ct_step(vec![
                tf_tree("g"),
                ct_evidence("i9", "g", &["base_not_green"])
            ]),
            Some("base_red")
        );
        assert_eq!(
            ct_step(vec![
                tf_tree("g"),
                ct_evidence("i9", "g", &["base_not_green", "head_not_green"])
            ]),
            Some("base_red")
        );
        // Probed at another sha (HEAD moved since): broken.
        assert_eq!(
            ct_step(vec![tf_tree("g"), ct_evidence("i9", "x", &[])]),
            Some("broken")
        );
        // Another invocation's record is not this one's.
        assert_eq!(
            ct_step(vec![tf_tree("g"), ct_evidence("i8", "g", &[])]),
            None
        );
    }

    /// The `test_first` probe appends `evidence.verify` for the base and the
    /// RED candidates (proposal bugfix-evidence-graph §3.2): a receipt of
    /// another sha, or of HEAD before the verify invocation was entered,
    /// is never the verify node's HEAD receipt.
    #[test]
    fn probe_receipts_of_other_shas_never_settle_the_head_verify() {
        let verify = |sha: &str, result: &str| {
            rec(
                "evidence.verify",
                json!({"sha": sha, "tree_hash": sha, "result": result, "stack_id": "s", "flaky": false}),
            )
        };
        let read = read(
            &ledger(vec![
                verify("a", "green"),
                verify("r", "fail"),
                tf_tree("g"),
                verify("g", "green"),
            ]),
            RUN,
        );
        assert!(read.error.is_none(), "{:?}", read.error);
        let state = fold(&read.ledger.records);
        let mut policy = state.policy().expect("pinned");
        policy.stacks = serde_json::from_value(json!([{
            "id": "s", "profile": "p", "digest": "d", "root": ".", "provision_root": ".",
            "depends_on": [], "gates_always": false, "selected_by": "explicit",
            "overrides_team": false, "ignored_overrides": [], "signals": []}]))
        .expect("a stack pin");
        let head_at = read.ledger.records.len() as Seq;
        // From the start: only HEAD's own receipt settles HEAD.
        let st = state.verify_state(&policy, 0).expect("a tree");
        assert_eq!(st.sha, "g");
        assert_eq!(st.receipts, vec![head_at]);
        // From an invocation entered after the probe: nothing is settled.
        let st = state.verify_state(&policy, head_at).expect("a tree");
        assert_eq!(st.unsettled, vec!["s".to_owned()]);
        assert!(st.keys.is_empty() && st.receipts.is_empty());
    }

    /// Mutation guard (M-1/M-5; the receipt rules M-2/M-4 live in `gate.rs`):
    /// every recorded verify result takes
    /// exactly its route — `green`/`fail`/`error` are keys (an `error` stack
    /// stays unsettled), `incomplete` is unsettled, `unavailable` holds
    /// `gate_unavailable`, `invalid` holds `verify_invalid` or, for
    /// `metadata_changed`, `repo_metadata_tampered`. A red result that routed
    /// as green, or an environment failure that routed as a rework, would
    /// each change one row.
    #[test]
    fn each_verify_result_takes_exactly_its_route() {
        let state_of = |result: &str, reason: Option<&str>| {
            let mut payload = json!({"sha": "g", "tree_hash": "g", "result": result,
                                     "stack_id": "s", "flaky": false});
            if let Some(r) = reason {
                payload["reason"] = json!(r);
            }
            let read = read(
                &ledger(vec![tf_tree("g"), rec("evidence.verify", payload)]),
                RUN,
            );
            assert!(read.error.is_none(), "{:?}", read.error);
            let state = fold(&read.ledger.records);
            let mut policy = state.policy().expect("pinned");
            policy.stacks = serde_json::from_value(json!([{
                "id": "s", "profile": "p", "digest": "d", "root": ".", "provision_root": ".",
                "depends_on": [], "gates_always": false, "selected_by": "explicit",
                "overrides_team": false, "ignored_overrides": [], "signals": []}]))
            .expect("a stack pin");
            let st = state.verify_state(&policy, 0).expect("a tree");
            let keys: Vec<&str> = st.keys.iter().copied().collect();
            (keys, st.unsettled.len(), st.receipts.len(), st.blocked)
        };
        assert_eq!(state_of("green", None), (vec!["green"], 0, 1, None));
        assert_eq!(state_of("fail", None), (vec!["fail"], 0, 1, None));
        assert_eq!(state_of("error", None), (vec!["error"], 1, 1, None));
        assert_eq!(state_of("incomplete", None), (vec![], 1, 0, None));
        assert_eq!(
            state_of("unavailable", None),
            (vec![], 1, 0, Some(Blocked::GateUnavailable))
        );
        assert_eq!(
            state_of("invalid", Some("checkout_changed")),
            (vec![], 1, 0, Some(Blocked::VerifyInvalid))
        );
        assert_eq!(
            state_of("invalid", Some("metadata_changed")),
            (vec![], 1, 0, Some(Blocked::RepoMetadataTampered))
        );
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

    #[test]
    fn a_pin_the_kit_cannot_reproduce_is_bundle_invalid() {
        let bytes = ledger(vec![]);
        let text = String::from_utf8(bytes).unwrap();
        let digest = graph::expand(&graph::core_stage1()).digest();
        // Re-seal with a different expanded digest.
        let mut out = Vec::new();
        for (i, line) in text.lines().enumerate() {
            let mut v: Value = serde_json::from_str(line).unwrap();
            if v["type"] == "bundle.pinned" {
                v["payload"]["graph"]["digest_expanded"] = json!("0".repeat(64));
            }
            let mut m = v.as_object().unwrap().clone();
            for k in ["seq", "prev_hash", "hash"] {
                m.remove(k);
            }
            if i == 0 {
                out = seal_genesis(RUN, m).unwrap();
            } else {
                let line = seal_next(&out, RUN, m).unwrap();
                out.extend_from_slice(&line);
            }
        }
        assert_ne!(digest, "0".repeat(64));
        assert_eq!(blocked(&out), Some(Blocked::BundleInvalid));
    }

    #[test]
    fn resume_releases_only_an_unstarted_serial_managed_allocation() {
        let fact = |kind, payload, attempt| {
            let mut record = rec(kind, payload);
            record.insert("task".into(), json!("t1"));
            record.insert("attempt".into(), json!(attempt));
            record
        };
        let mut facts = vec![
            fact(
                "attempt.reserved",
                json!({"task": "t1", "attempt": 1, "nonce": "old", "cause": "initial"}),
                1,
            ),
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "work", "kind": "agent_step", "scope": "task", "cause": "start", "inputs": {}}),
            ),
            fact(
                "managed.allocated",
                json!({"generation": 1, "invocation": "i1", "attempt": 1, "path": "/task", "base_oid": "a", "task_ref": "refs/heads/af/r/t1/head", "expected_integration": "a", "manifest_digest": "d"}),
                1,
            ),
        ];
        let after_resume = |mut records: Vec<_>, supersedes| {
            records.push(rec("run.paused", json!({"cause": "user"})));
            records.push(rec("run.resumed", json!({})));
            records.push(fact(
                "attempt.reserved",
                json!({"task": "t1", "attempt": 2, "nonce": "new", "cause": "resume", "supersedes_attempt": supersedes}),
                2,
            ));
            let read = read(&ledger_with_managed_worker(records, true), RUN);
            assert!(read.error.is_none(), "{:?}", read.error);
            read.ledger.records
        };
        let retired = after_resume(facts.clone(), Some(1));
        assert_eq!(fold(&retired).decide(), Decision::Spawn);
        assert!(!crate::recovery::managed_unknown_unproven(&retired));

        let unproven = after_resume(facts.clone(), None);
        assert_eq!(
            fold(&unproven).decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert!(crate::recovery::managed_unknown_unproven(&unproven));

        facts.push(fact(
            "worker.started",
            json!({"kind": "spawned", "pid": 42, "start_time": 7, "pgid": 42}),
            1,
        ));
        let started = after_resume(facts, Some(1));
        assert_eq!(
            fold(&started).decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert!(crate::recovery::managed_unknown_unproven(&started));
    }

    #[test]
    fn resume_retires_a_serial_allocation_only_with_its_pause_stop() {
        let fact = |kind, payload| {
            let mut record = rec(kind, payload);
            record.insert("task".into(), json!("t1"));
            record.insert("attempt".into(), json!(1));
            record
        };
        let mut facts = vec![
            fact(
                "attempt.reserved",
                json!({"task": "t1", "attempt": 1, "nonce": "old", "cause": "initial"}),
            ),
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "work", "kind": "agent_step", "scope": "task", "cause": "start", "inputs": {}}),
            ),
            fact(
                "managed.allocated",
                json!({"generation": 1, "invocation": "i1", "attempt": 1, "path": "/task", "base_oid": "a", "task_ref": "refs/heads/af/r/t1/head", "expected_integration": "a", "manifest_digest": "d"}),
            ),
            fact(
                "managed.started",
                json!({"generation": 1, "invocation": "i1", "attempt": 1, "provider": "codex", "model_requested": "fixture", "provider_path": "/tool", "provider_version": "1", "provider_digest": "d", "argv_digest": "d", "boot_epoch": "boot", "namespace_dev": 1, "namespace_ino": 2, "supervisor_pid": 41, "supervisor_start": 7}),
            ),
        ];
        let pause = rec("run.paused", json!({"cause": "user"}));
        let stop = json!({"generation": 1, "invocation": "i1", "attempt": 1, "quiescent": true,
            "exit_code": null, "signal": 9, "interrupted": false, "timed_out": false,
            "escaped": false, "output_truncated": false, "spawn_errno": null});
        let mut reservation = rec(
            "attempt.reserved",
            json!({"task": "t1", "attempt": 2, "nonce": "new", "cause": "resume", "supersedes_attempt": 1}),
        );
        reservation.insert("task".into(), json!("t1"));
        reservation.insert("attempt".into(), json!(2));
        let check = |mut paused: Vec<_>,
                     reservation: Map<String, Value>,
                     retired: bool,
                     collectible: bool| {
            paused.push(rec("run.resumed", json!({})));
            paused.push(reservation);
            let read = read(&ledger_with_managed_worker(paused, true), RUN);
            assert!(read.error.is_none(), "{:?}", read.error);
            let records = read.ledger.records;
            let allocation = records
                .iter()
                .find(|r| r.kind == "managed.allocated")
                .unwrap();
            assert_eq!(
                is_unretired_managed_allocation(&records, allocation),
                !retired
            );
            let expected = if retired {
                Decision::Spawn
            } else {
                Decision::Blocked(Blocked::UnknownUnresolved)
            };
            assert_eq!(fold(&records).decide(), expected);
            assert_eq!(
                crate::recovery::managed_unknown_unproven(&records),
                !retired && !collectible
            );
        };
        let mut stopped_before_pause = facts.clone();
        stopped_before_pause.push(fact("managed.stopped", stop.clone()));
        stopped_before_pause.push(pause.clone());
        check(stopped_before_pause, reservation.clone(), false, false);
        facts.push(pause);
        check(facts.clone(), reservation.clone(), false, false);
        for (field, value) in [
            ("quiescent", json!(false)),
            ("generation", json!(2)),
            ("invocation", json!("other")),
            ("attempt", json!(2)),
            ("interrupted", json!(true)),
            ("escaped", json!(true)),
        ] {
            let mut altered = stop.clone();
            altered[field] = value;
            let mut paused = facts.clone();
            paused.push(fact("managed.stopped", altered));
            check(paused, reservation.clone(), false, false);
        }
        let mut timed_out = stop.clone();
        timed_out["timed_out"] = json!(true);
        let mut timed_out_after_pause = facts.clone();
        timed_out_after_pause.push(fact("managed.stopped", timed_out));
        check(timed_out_after_pause, reservation.clone(), true, false);
        let mut success = stop.clone();
        success["exit_code"] = json!(0);
        success["signal"] = Value::Null;
        let mut succeeded = facts.clone();
        succeeded.push(fact("managed.stopped", success));
        check(succeeded, reservation.clone(), false, true);
        let mut cancelled = facts.clone();
        cancelled.push(fact(
            "attempt.cancelled",
            json!({"task": "t1", "attempt": 1, "authorized_by": {"kind": "human", "channel": "chat"}}),
        ));
        cancelled.push(fact("managed.stopped", stop.clone()));
        check(cancelled, reservation.clone(), false, false);
        facts.push(fact("managed.stopped", stop));
        let mut unrelated = reservation.clone();
        unrelated.get_mut("payload").unwrap()["supersedes_attempt"] = json!(3);
        check(facts.clone(), unrelated, false, false);
        check(facts, reservation, true, false);
    }

    #[test]
    fn managed_reentry_blocks_before_reserving_another_attempt() {
        let bytes = ledger(vec![
            rec(
                "managed.allocated",
                json!({"generation": 1, "invocation": "work-first", "attempt": 3, "path": "/task", "base_oid": "a", "task_ref": "refs/heads/af/r/t1/head", "expected_integration": "a", "manifest_digest": "d"}),
            ),
            rec(
                "managed.applied",
                json!({"generation": 1, "invocation": "work-first", "attempt": 3, "candidate": "c"}),
            ),
            rec(
                "node.entered",
                json!({"invocation": "work-second", "path": "work", "kind": "agent_step", "scope": "task", "cause": "start", "inputs": {}}),
            ),
        ]);
        let read = read(&bytes, RUN);
        assert!(read.error.is_none(), "{:?}", read.error);
        let state = fold(&read.ledger.records);
        let step = state.agent_step(
            &state.graph().unwrap(),
            &state.policy().unwrap(),
            state.active().unwrap(),
        );
        assert!(matches!(step, Step::Block(Blocked::UnknownUnresolved)));
        assert_eq!(
            crate::recovery::of_decision(
                &read.ledger.records,
                &Decision::Blocked(Blocked::UnknownUnresolved)
            ),
            Some((
                crate::recovery::Class::AbortOnly,
                vec![crate::recovery::Exit::Abort]
            ))
        );
    }

    #[test]
    fn spec_then_plan_then_render_at_work() {
        let item = json!({"spec_id": "S1", "requirement": "r", "verifier": {"kind": "manual"}});
        let base = vec![
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run",
                                       "cause": "start", "inputs": {}}),
            ),
            rec(
                "spec.baselined",
                json!({"rev": 1, "cause": "initial", "artifact_path": "s",
                                         "artifact_digest": "d", "items": [item]}),
            ),
        ];
        let state = |extra: Vec<Map<String, Value>>| {
            let bytes = ledger([base.clone(), extra].concat());
            let r = read(&bytes, RUN);
            fold(&r.ledger.records).next_step()
        };
        let first = state(vec![]);
        assert_eq!(
            first.decision,
            Decision::Advance {
                node: "spec".into(),
                key: "baselined".into(),
                to: "plan".into()
            }
        );
        let Effect::Edge { edge, .. } = first.effect else {
            panic!()
        };
        assert_eq!(edge.to_invocation, "i2");
        let at_plan = state(vec![rec("edge.taken", edge_payload(&edge, "x"))]);
        assert_eq!(at_plan.decision, Decision::Render);
    }

    /// Drive `next_step` to a fixed point the way `continue` does (edges and
    /// the revision baseline only), returning the final step and the records.
    fn drive(mut records: Vec<Map<String, Value>>) -> (Next, Vec<Map<String, Value>>) {
        for _ in 0..16 {
            let bytes = ledger(records.clone());
            let r = read(&bytes, RUN);
            let step = fold(&r.ledger.records).next_step();
            match &step.effect {
                Effect::Edge { edge, .. } => {
                    records.push(rec("edge.taken", edge_payload(edge, "x")))
                }
                Effect::Baseline {
                    rev,
                    from,
                    artifact_path,
                    artifact_digest,
                    items,
                } => {
                    records.push(rec(
                        "spec.baselined",
                        json!({"rev": rev, "cause": "revision", "from": from,
                               "artifact_path": artifact_path, "artifact_digest": artifact_digest,
                               "items": items}),
                    ));
                }
                _ => return (step, records),
            }
        }
        panic!("no fixed point")
    }

    #[test]
    fn a_confirmed_delta_takes_one_revision_and_the_reentered_plan_asks_again() {
        let item = json!({"spec_id": "S1", "requirement": "r", "verifier": {"kind": "manual"}});
        let changed = json!({"kind": "modified", "spec_id": "S1", "requirement_before": "r",
                             "requirement_after": "r2", "verifier": {"kind": "manual", "target": null}});
        let actor =
            json!({"kind": "human", "channel": "chat", "session_id": null, "turn_ref": null});
        let mut records = vec![
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run",
                                       "cause": "start", "inputs": {}}),
            ),
            rec(
                "spec.baselined",
                json!({"rev": 1, "cause": "initial", "artifact_path": "s",
                                         "artifact_digest": "d", "items": [item]}),
            ),
        ];
        let (step, r) = drive(records);
        assert_eq!(step.decision, Decision::Render);
        records = r;
        records.push(rec(
            "plan.validated",
            json!({"rev": 1, "cause": "initial", "spec_rev": 1,
                                                  "tasks": [{"task_id": "t1", "def_digest": "d"}]}),
        ));
        let (_, r) = drive(records);
        records = r;
        records.push(rec("spec.delta_confirmed", json!({
            "rev": 2, "supersedes_rev": 1, "items": [changed], "delta_digest": "D", "artifact_digest": "A",
            "authorized_by": actor, "recorded_by": {"kind": "agent"}})));
        let (step, r) = drive(records.clone());
        assert_eq!(step.decision, Decision::Render);
        let bytes = ledger(r.clone());
        let read = read(&bytes, RUN);
        let state = fold(&read.ledger.records);
        assert_eq!(state.revisions(), 1);
        assert_eq!(state.active().map(|i| i.path.as_str()), Some("plan"));
        // INV-2: the same prefix decides the same; replaying it again takes no second revision.
        let (again, r2) = drive(r.clone());
        assert_eq!(again.decision, step.decision);
        assert_eq!(r2.len(), r.len());
    }

    #[test]
    fn required_read_blocks_index_mode_until_full_skill_read_and_passes_inline() {
        let skill_sha = "1111111111111111111111111111111111111111111111111111111111111111";
        let wrong_sha = "2222222222222222222222222222222222222222222222222222222222222222";
        let task_rec = |kind: &str, payload: Value| {
            let mut r = rec(kind, payload);
            r.insert("task".into(), json!("t1"));
            r.insert("attempt".into(), json!(1));
            r
        };
        let build_ledger = |index_mode: bool,
                            required_read: bool,
                            skill_reads: Vec<Map<String, Value>>| {
            let digest = graph::expand(&graph::core_stage1()).digest();
            let mut bundle_payload = json!({
                "graph": {"id": "core-stage1", "version": 1, "digest_source": "d", "digest_expanded": digest,
                          "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
                          "loader_format": "1", "source": null, "eval_status": "candidate", "selected_by": "explicit"},
                "team": null,
                "skills": {
                    "guard-skill": {
                        "sha256": skill_sha, "tier": "kit", "bytes": 5000, "inject": [],
                        "available": [], "source": {"kind": "kit"}, "eval_status": "candidate",
                        "shadows": [], "host_delivery": "offered",
                        "attached_to": [{"path": "work", "cause": "attached:team"}],
                        "locked": false, "shadowable": false, "required_read": required_read
                    }
                },
                "skills_placements": {
                    "work": [["guard-skill", skill_sha, "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", null]]
                },
                "skills_skipped": {
                    "work": [{"name": "clean-architecture-core", "reason": "architecture:compiler"}]
                },
                "profile": {"stacks": [], "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                            "detect_rules_digest": "d", "stacks_declaration_digest": "d", "effective_digest": "d"}
            });
            if index_mode {
                bundle_payload["skills_form"] = json!({"work": "index"});
            }
            let created = rec(
                "run.created",
                json!({
                    "kit_version": "x", "render_format": "r", "pricing_digest": "d", "prompt_protocol_digest": "d",
                    "providers": [], "host_compat": {"host": "claude", "registered": true, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a", "cost": {"coverage": "c"},
                    "security_digest": "S"
                }),
            );
            let limits = rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3, "max_plan_submissions": 5,
                    "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [1]}, "verify": {"rerun_on_fail": 1},
                    "changed_paths_max": 10
                }),
            );
            let mut list = vec![
                limits,
                rec("bundle.pinned", bundle_payload),
                observed(1, "h1", "R1", "S", None),
                rec(
                    "node.entered",
                    json!({"invocation": "work#1", "path": "work", "kind": "agent_step", "scope": "task", "cause": "start", "inputs": {}}),
                ),
                task_rec(
                    "attempt.reserved",
                    json!({"task": "t1", "attempt": 1, "nonce": "n", "cause": "initial"}),
                ),
                task_rec(
                    "evidence.tree",
                    json!({"sha": "c1", "clean": true, "diff": {"base_oid": "a", "target_oid": "c1"},
                           "changed_paths": ["src/lib.rs"], "changed_paths_digest": "d",
                           "changed_paths_truncated": false, "tree_hash": "c1"}),
                ),
            ];
            list.extend(skill_reads);
            let mut bytes = seal_genesis(RUN, created).unwrap();
            for r in list {
                let line = seal_next(&bytes, RUN, r).unwrap();
                bytes.extend_from_slice(&line);
            }
            let parsed = read(&bytes, RUN);
            let state = fold(&parsed.ledger.records);
            (bytes, state)
        };

        // 1. Index mode + required_read + NO skill.read -> fail-closed Wait(SkillReadPending).
        let (bytes_unread, state_unread) = build_ledger(true, true, Vec::new());
        assert_eq!(
            next(&bytes_unread, RUN),
            Decision::Wait {
                on: WaitOn::SkillReadPending
            }
        );
        assert_eq!(
            state_unread.missing_required_skill_reads_current(),
            vec![("guard-skill".to_owned(), "SKILL.md".to_owned())]
        );

        // 2. Partial read or wrong sha256 still fails closed on SkillReadPending.
        let (bytes_partial, _) = build_ledger(
            true,
            true,
            vec![rec(
                "skill.read",
                json!({"invocation": "work#1", "attempt": 1, "skill": "guard-skill",
                       "file": "SKILL.md", "sha256": skill_sha, "offset": 1, "limit": 10,
                       "coverage": "partial", "line": 0}),
            )],
        );
        assert_eq!(
            next(&bytes_partial, RUN),
            Decision::Wait {
                on: WaitOn::SkillReadPending
            }
        );

        let (bytes_wrong_sha, _) = build_ledger(
            true,
            true,
            vec![rec(
                "skill.read",
                json!({"invocation": "work#1", "attempt": 1, "skill": "guard-skill",
                       "file": "SKILL.md", "sha256": wrong_sha, "offset": null, "limit": null,
                       "coverage": "full", "line": 0}),
            )],
        );
        assert_eq!(
            next(&bytes_wrong_sha, RUN),
            Decision::Wait {
                on: WaitOn::SkillReadPending
            }
        );

        // 3. Full read matching pinned sha256 unlocks transition to verify.
        let (bytes_full, state_full) = build_ledger(
            true,
            true,
            vec![rec(
                "skill.read",
                json!({"invocation": "work#1", "attempt": 1, "skill": "guard-skill",
                       "file": "SKILL.md", "sha256": skill_sha, "offset": null, "limit": null,
                       "coverage": "full", "line": 0}),
            )],
        );
        assert!(
            matches!(next(&bytes_full, RUN), Decision::Advance { .. }),
            "expected Advance, got {:?}",
            next(&bytes_full, RUN)
        );
        assert!(state_full.missing_required_skill_reads_current().is_empty());

        // 4. Inline mode auto-satisfies required_read without any skill.read.
        let (bytes_inline, _) = build_ledger(false, true, Vec::new());
        assert!(
            matches!(next(&bytes_inline, RUN), Decision::Advance { .. }),
            "expected Advance, got {:?}",
            next(&bytes_inline, RUN)
        );

        // 5. Kill-switch mutation proof: disabling required_read on index-mode stops blocking.
        let (bytes_unrequired, _) = build_ledger(true, false, Vec::new());
        assert!(
            matches!(next(&bytes_unrequired, RUN), Decision::Advance { .. }),
            "expected Advance, got {:?}",
            next(&bytes_unrequired, RUN)
        );
    }
}

#[cfg(test)]
mod parallel_tests {
    //! `parallel@1` through fixture ledgers (proposal parallel-fanout §6):
    //! the controller facts a launcher, verify and integration would append
    //! are written here; every other record is what `next()` asks for.
    use super::*;
    use crate::ledger::seal_genesis;
    use crate::seal_next;
    use alloc::vec;
    use serde_json::{Map, Value, json};

    const RUN: &str = "0192f3a4-5b6c-7000-8000-00000000000a";

    fn rec(
        kind: &str,
        payload: Value,
        task: Option<&str>,
        attempt: Option<u64>,
    ) -> Map<String, Value> {
        let mut r = json!({"ts": "t", "type": kind, "run": RUN, "schema": 1,
                           "actor": {"kind": "controller"}, "payload": payload});
        if let Some(t) = task {
            r["task"] = json!(t);
        }
        if let Some(a) = attempt {
            r["attempt"] = json!(a);
        }
        r.as_object().cloned().unwrap()
    }

    fn base() -> Vec<Map<String, Value>> {
        let digest = graph::expand(&graph::parallel_stage1()).digest();
        let item =
            |id: &str| json!({"spec_id": id, "requirement": "r", "verifier": {"kind": "manual"}});
        vec![
            rec(
                "policy.pinned",
                json!({
                "max_attempts": 2, "max_plan_revs": 2, "review_rounds_max": 2, "max_plan_submissions": 5,
                "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
                "provider_retry": {"max": 3, "backoff_s": [1]}, "verify": {"rerun_on_fail": 0},
                "changed_paths_max": 10, "max_parallel": 2}),
                None,
                None,
            ),
            rec(
                "bundle.pinned",
                json!({
                "graph": {"id": "parallel", "version": 1, "digest_source": "d", "digest_expanded": digest,
                          "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
                          "loader_format": "1", "source": null, "eval_status": "candidate", "selected_by": "explicit"},
                "team": null, "skills": {}, "skills_placements": {},
                "profile": {"stacks": [{"id": "default", "profile": "p", "digest": "d", "root": ".",
                                        "provision_root": ".", "depends_on": [], "gates_always": false,
                                        "selected_by": "explicit", "overrides_team": false,
                                        "ignored_overrides": [], "signals": []}],
                            "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                            "detect_rules_digest": "d", "stacks_declaration_digest": "d", "effective_digest": "d"}}),
                None,
                None,
            ),
            rec(
                "ws.allocated",
                json!({"ws": "int-1", "kind": "integration", "path": "/int", "branch": "refs/heads/int-1",
                                      "base_oid": "b0", "host_registrations": null}),
                None,
                None,
            ),
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run",
                                       "cause": "start", "inputs": {}}),
                None,
                None,
            ),
            rec(
                "spec.baselined",
                json!({"rev": 1, "cause": "initial", "artifact_path": "s", "artifact_digest": "d",
                                         "items": [item("S1"), item("S2")]}),
                None,
                None,
            ),
            tree("s1", true),
        ]
    }

    fn tree(sha: &str, clean: bool) -> Map<String, Value> {
        rec(
            "evidence.tree",
            json!({"sha": sha, "clean": clean, "diff": {"base_oid": "b0", "target_oid": sha},
                                    "changed_paths": [".agent-flow/spec.md"], "changed_paths_digest": "d",
                                    "changed_paths_truncated": false, "tree_hash": format!("T{sha}")}),
            None,
            None,
        )
    }

    fn records(list: &[Map<String, Value>]) -> Vec<Record> {
        let created = rec(
            "run.created",
            json!({
            "kit_version": "x", "render_format": "r", "pricing_digest": "d", "prompt_protocol_digest": "d",
            "providers": [], "host_compat": {"host": "claude", "registered": true, "roles": []},
            "enforcement": "none", "integration_base_oid": "b0", "cost": {"coverage": "c"},
            "security_digest": "S"}),
            None,
            None,
        );
        let mut bytes = seal_genesis(RUN, created).unwrap();
        for r in list {
            let line = seal_next(&bytes, RUN, r.clone()).unwrap();
            bytes.extend_from_slice(&line);
        }
        let read = read(&bytes, RUN);
        assert!(read.error.is_none(), "{:?}", read.error);
        read.ledger.records
    }

    /// Carry out what `next()` asks for the way `continue` does, until it
    /// needs a launch, a verify, a merge or is blocked.
    fn drive(list: &mut Vec<Map<String, Value>>) -> Next {
        for _ in 0..64 {
            let step = fold(&records(list)).next_step();
            match step.effect.clone() {
                Effect::Edge { edge, evidenced, .. } => {
                    if let Some((sha, attempt)) = evidenced {
                        list.push(rec("task.evidenced", json!({"sha": sha}), edge.task.as_deref(), Some(attempt)));
                    }
                    if edge.key == "joined" {
                        list.push(rec("fan_out.joined", json!({}), None, None));
                    }
                    list.push(rec("edge.taken", edge_payload(&edge, "x"), edge.task.as_deref(), None));
                }
                Effect::Enter { task, invocation, path, kind, cause, inputs } => list.push(rec(
                    "node.entered",
                    json!({"invocation": invocation, "path": path, "kind": kind, "scope": "task",
                           "task": task, "cause": cause, "inputs": inputs}),
                    Some(&task),
                    None,
                )),
                Effect::Reserve { task, attempt, cause, .. } => list.push(rec(
                    "attempt.reserved",
                    json!({"task": task, "attempt": attempt, "nonce": format!("n-{task}-{attempt}"), "cause": cause}),
                    Some(&task),
                    Some(attempt),
                )),
                _ => return step,
            }
        }
        panic!("no fixed point")
    }

    fn to_fan_out() -> Vec<Map<String, Value>> {
        let mut list = base();
        let step = drive(&mut list);
        assert_eq!(step.decision, Decision::Render, "at the plan node");
        list.push(rec("plan.validated", json!({"rev": 1, "cause": "initial", "spec_rev": 1,
            "tasks": [{"task_id": "t2", "def_digest": "d2"}, {"task_id": "t1", "def_digest": "d1"}]}), None, None));
        let step = drive(&mut list);
        assert_eq!(step.decision, Decision::Spawn);
        list
    }

    fn work_invocation(list: &[Map<String, Value>], task: &str) -> String {
        let state = fold(&records(list));
        state
            .instances
            .get(task)
            .and_then(|v| v.last())
            .map(|i| i.id.clone())
            .unwrap()
    }

    fn attempt(list: &[Map<String, Value>], task: &str) -> u64 {
        fold(&records(list))
            .latest_attempt
            .get(task)
            .copied()
            .unwrap()
    }

    /// The launcher's facts: allocated, stopped (quiescent) and published.
    fn publish(list: &mut Vec<Map<String, Value>>, task: &str, candidate: &str, base: &str) {
        let n = attempt(list, task);
        let inv = work_invocation(list, task);
        list.push(rec(
            "managed.allocated",
            json!({"generation": n, "invocation": inv, "attempt": n, "path": "/g",
            "base_oid": base, "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"),
            "expected_integration": base, "manifest_digest": "m"}),
            Some(task),
            Some(n),
        ));
        list.push(rec("managed.stopped", json!({"generation": n, "invocation": inv, "attempt": n, "quiescent": true,
            "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false, "escaped": false,
            "output_truncated": false, "spawn_errno": null}), Some(task), Some(n)));
        list.push(rec(
            "task.published",
            json!({"generation": n, "invocation": inv, "attempt": n,
            "candidate": candidate, "tree_hash": format!("T{candidate}"), "base_oid": base,
            "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"), "changed_paths": ["src/x"],
            "changed_paths_digest": "d", "changed_paths_truncated": false}),
            Some(task),
            Some(n),
        ));
    }

    fn verified(list: &mut Vec<Map<String, Value>>, task: &str, candidate: &str, result: &str) {
        let n = attempt(list, task);
        list.push(rec(
            "evidence.verify",
            json!({"sha": candidate, "tree_hash": format!("T{candidate}"),
            "result": result, "stack_id": "default", "flaky": false}),
            Some(task),
            Some(n),
        ));
    }

    fn reserved(list: &[Map<String, Value>], task: &str) -> Vec<(u64, String)> {
        records(list)
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::AttemptReserved(a) if a.task == task => {
                    Some((a.attempt, alloc::format!("{:?}", a.cause)))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn instances_enter_and_reserve_in_task_id_order_and_join_is_all() {
        let mut list = to_fan_out();
        assert_eq!(reserved(&list, "t1"), vec![(1, "Initial".into())]);
        assert_eq!(reserved(&list, "t2"), vec![(1, "Initial".into())]);
        // Entered in task_id order although the plan lists t2 first.
        let entered: Vec<String> = records(&list)
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::NodeEntered(e) if e.scope == crate::record::Scope::Task => e.task.clone(),
                _ => None,
            })
            .collect();
        assert_eq!(entered, ["t1", "t2"]);
        publish(&mut list, "t2", "c2", "s1");
        let step = drive(&mut list);
        assert_eq!(
            step.decision,
            Decision::Verify {
                sha: "c2".into(),
                stacks: vec!["default".into()]
            }
        );
        verified(&mut list, "t2", "c2", "green");
        // t2 evidenced, t1 not launched: no join on the first evidenced (F5).
        let step = drive(&mut list);
        assert_eq!(step.decision, Decision::Spawn);
        let state = fold(&records(&list));
        assert!(
            !records(&list)
                .iter()
                .any(|r| matches!(r.payload, Payload::FanOutJoined(_)))
        );
        assert_eq!(state.instance_spawn("t1").map(|(_, n)| n), Some(1));
        assert_eq!(state.instance_spawn("t2"), None);
        publish(&mut list, "t1", "c1", "s1");
        drive(&mut list);
        verified(&mut list, "t1", "c1", "green");
        let step = drive(&mut list);
        assert_eq!(step.decision, Decision::Merge);
        let job = fold(&records(&list)).integrate_job().unwrap();
        assert_eq!(job.chain, ["s1"]);
        assert_eq!(job.next, Some(("t1".into(), 1, "c1".into(), "s1".into())));
    }

    /// F4 (the ledger half): completion order is not an input — two ledgers
    /// whose branches finish in opposite orders decide the same join and the
    /// same integration order (task_id).
    /// The end records of a branch attempt the time limit stopped, which then
    /// exited 0, with the worker's non-consuming `provider.error`
    /// (managed-timeout-exit0.md §2): the collector closes the generation with
    /// `task.failed{timeout}` and the cause is `unknown`, never `completed`.
    fn timed_out_branch(list: &mut Vec<Map<String, Value>>, task: &str, with_failed: bool) {
        let n = attempt(list, task);
        let inv = work_invocation(list, task);
        list.push(rec(
            "managed.allocated",
            json!({"generation": n, "invocation": inv, "attempt": n, "path": "/g",
            "base_oid": "s1", "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"),
            "expected_integration": "s1", "manifest_digest": "m"}),
            Some(task),
            Some(n),
        ));
        list.push(rec(
            "provider.error",
            json!({"call_id": "c1", "kind": "worker", "category": "rate_limit",
                   "observed_from": "result", "observed_at": "t"}),
            Some(task),
            Some(n),
        ));
        list.push(rec(
            "cost.call",
            json!({"call_id": "c1", "kind": "worker", "model_requested": null, "kit_version": "x",
                   "status": "observed", "attempt": n, "node_invocation": inv}),
            Some(task),
            Some(n),
        ));
        list.push(rec(
            "worker.exited",
            json!({"exit_code": 0, "cause": "unknown", "compactions": 0,
                   "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}),
            Some(task),
            Some(n),
        ));
        list.push(rec(
            "managed.stopped",
            json!({"generation": n, "invocation": inv, "attempt": n, "quiescent": true,
                   "exit_code": 0, "signal": null, "interrupted": false, "timed_out": true,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
            Some(task),
            Some(n),
        ));
        if with_failed {
            list.push(rec(
                "task.failed",
                json!({"cause": "timeout"}),
                Some(task),
                Some(n),
            ));
        }
    }

    #[test]
    fn a_timed_out_branch_with_a_worker_error_never_blocks_the_run_as_provider_unavailable() {
        // Fan-out: the branch's worker error is the branch's own (closed by
        // `task.failed{timeout}`, parallel-fanout §10.5); the run-level
        // provider-slot check ignores it, so the run carries on: the branch
        // is retried (attempt 2, `spawn`). Before the stop is collected, the
        // generation is simply running — not blocked either.
        let mut list = to_fan_out();
        timed_out_branch(&mut list, "t1", false);
        let step = drive(&mut list);
        assert!(
            !matches!(
                step.decision,
                Decision::Blocked(Blocked::ProviderUnavailable { .. })
            ),
            "{:?}",
            step.decision
        );
        let mut list = to_fan_out();
        timed_out_branch(&mut list, "t1", true);
        let step = drive(&mut list);
        assert_eq!(step.decision, Decision::Spawn);
        assert_eq!(reserved(&list, "t1").last().map(|r| r.0), Some(2));
        assert_eq!(reserved(&list, "t2").len(), 1, "t2 is not touched");
    }

    #[test]
    fn completion_order_never_changes_the_join_or_the_integration_order() {
        let finish = |first: &str, second: &str| {
            let mut list = to_fan_out();
            for t in [first, second] {
                let c = alloc::format!("c-{t}");
                publish(&mut list, t, &c, "s1");
                drive(&mut list);
                verified(&mut list, t, &c, "green");
                drive(&mut list);
            }
            let state = fold(&records(&list));
            (state.decide(), state.integrate_job().unwrap().next)
        };
        let a = finish("t1", "t2");
        let b = finish("t2", "t1");
        assert_eq!(a, b);
        assert_eq!(a.0, Decision::Merge);
        assert_eq!(a.1.map(|n| n.0), Some("t1".into()));
    }

    /// F7 (fixture-ledger injection): a conflict retries only that branch, as
    /// a retry attempt; repeated conflicts end at attempt_cap.
    #[test]
    fn a_conflict_retries_only_that_branch_and_repeats_end_at_attempt_cap() {
        let mut list = to_fan_out();
        for t in ["t1", "t2"] {
            let c = alloc::format!("c-{t}");
            publish(&mut list, t, &c, "s1");
            drive(&mut list);
            verified(&mut list, t, &c, "green");
            drive(&mut list);
        }
        list.push(rec(
            "integration.merged",
            json!({"sha": "c-t1"}),
            Some("t1"),
            Some(1),
        ));
        let mut head = "c-t1".to_owned();
        for round in 1..=3u64 {
            let n = attempt(&list, "t2");
            list.push(rec(
                "integration.conflict",
                json!({"paths": ["f"]}),
                Some("t2"),
                Some(n),
            ));
            list.push(tree(&head, true));
            let step = drive(&mut list);
            if round == 3 {
                // max_attempts 2: the third conflict is the cap.
                assert_eq!(step.decision, Decision::Blocked(Blocked::AttemptCap));
                assert_eq!(fold(&records(&list)).blocked_task().as_deref(), Some("t2"));
                break;
            }
            assert_eq!(step.decision, Decision::Spawn, "round {round}");
            assert_eq!(reserved(&list, "t2").last().unwrap().1, "Retry");
            assert_eq!(reserved(&list, "t1").len(), 1, "t1 never runs again");
            let c = alloc::format!("c-t2-{round}");
            publish(&mut list, "t2", &c, &head);
            drive(&mut list);
            verified(&mut list, "t2", &c, "green");
            let step = drive(&mut list);
            assert_eq!(step.decision, Decision::Merge);
            // Based on the integration head: the retried candidate is next.
            assert_eq!(
                fold(&records(&list))
                    .integrate_job()
                    .unwrap()
                    .next
                    .map(|n| n.3),
                Some(head.clone())
            );
            head = head.clone();
        }
    }

    /// Mutation guard (M-28): `max_node_invocations` is a hard bound on the
    /// run's invocation count — however small it is, the fold never counts
    /// more than that (the fan-out instance entry and instance edge checks
    /// each hold their own boundary here), and a roomy pin blocks nothing.
    #[test]
    fn graph_fuel_bounds_the_invocation_count_at_every_pin() {
        let scenario = |fuel: Option<u64>| -> (u64, Option<Blocked>) {
            let mut list = base();
            list[0]["payload"]["max_node_invocations"] = json!(fuel);
            let count = |list: &[Map<String, Value>]| fold(&records(list)).count() as u64;
            let stop = |step: &Next| match &step.decision {
                Decision::Blocked(b) => Some(b.clone()),
                _ => None,
            };
            let step = drive(&mut list);
            if let Some(b) = stop(&step) {
                return (count(&list), Some(b));
            }
            list.push(rec("plan.validated", json!({"rev": 1, "cause": "initial", "spec_rev": 1,
                "tasks": [{"task_id": "t2", "def_digest": "d2"}, {"task_id": "t1", "def_digest": "d1"}]}), None, None));
            let step = drive(&mut list);
            if let Some(b) = stop(&step) {
                return (count(&list), Some(b));
            }
            for (task, cand) in [("t1", "c1"), ("t2", "c2")] {
                publish(&mut list, task, cand, "s1");
                let step = drive(&mut list);
                if let Some(b) = stop(&step) {
                    return (count(&list), Some(b));
                }
                verified(&mut list, task, cand, "green");
                let step = drive(&mut list);
                if let Some(b) = stop(&step) {
                    return (count(&list), Some(b));
                }
            }
            (count(&list), None)
        };
        let (needed, roomy) = scenario(None);
        assert_eq!(roomy, None, "no fuel pin: the scenario runs through");
        for fuel in 1..needed {
            let (count, blocked) = scenario(Some(fuel));
            assert!(count <= fuel, "fuel {fuel}: {count} invocations counted");
            assert_eq!(blocked, Some(Blocked::GraphFuel), "fuel {fuel}");
        }
        assert_eq!(scenario(Some(needed)), (needed, None), "exactly enough");
    }

    /// Mutation guard (M-28, run-level fuel): an invocation count already
    /// past `max_node_invocations` blocks the run even when no edge is
    /// ready — the edge-time check (`count + 1 > fuel`) never sees a plan
    /// node that still waits for its plan, so this layer holds alone. The
    /// pin is a real one (`max_node_invocations` is at least 1): the run
    /// sits at the plan node with two invocations (spec, plan) counted and
    /// a fuel of 1.
    #[test]
    fn a_run_past_its_invocation_bound_blocks_without_any_ready_edge() {
        let mut list: Vec<Map<String, Value>> = base().into_iter().take(5).collect();
        list[0]["payload"]["max_node_invocations"] = json!(2);
        let step = drive(&mut list);
        assert_eq!(
            step.decision,
            Decision::Render,
            "at the plan node, nothing ready"
        );
        assert_eq!(fold(&records(&list)).count(), 2);
        let decision = |list: &[Map<String, Value>]| fold(&records(list)).next_step().decision;
        assert_ne!(decision(&list), Decision::Blocked(Blocked::GraphFuel));
        list[0]["payload"]["max_node_invocations"] = json!(1);
        assert_eq!(decision(&list), Decision::Blocked(Blocked::GraphFuel));
    }

    /// Mutation guard (M-28, conflict retry cap): at `max_attempts` the
    /// conflict that would need one more retry blocks at once — no new
    /// instance of the branch is entered first (the reserve-time check
    /// would catch it only after that entry). Both branches go the
    /// protocol's way — published, verified green, `merge` — and t1 is
    /// integrated; then t2's candidate conflicts round after round with the
    /// integration head observed again.
    #[test]
    fn a_capped_integration_conflict_enters_no_further_instance() {
        let entered = |list: &[Map<String, Value>]| {
            list.iter().filter(|r| r["type"] == "node.entered").count()
        };
        let mut list = to_fan_out();
        for t in ["t1", "t2"] {
            let c = alloc::format!("c-{t}");
            publish(&mut list, t, &c, "s1");
            drive(&mut list);
            verified(&mut list, t, &c, "green");
            drive(&mut list);
        }
        assert_eq!(drive(&mut list).decision, Decision::Merge);
        list.push(rec(
            "integration.merged",
            json!({"sha": "c-t1"}),
            Some("t1"),
            Some(1),
        ));
        let head = "c-t1".to_owned();
        for round in 1..=3u64 {
            let n = attempt(&list, "t2");
            let before = entered(&list);
            list.push(rec(
                "integration.conflict",
                json!({"paths": ["f"]}),
                Some("t2"),
                Some(n),
            ));
            list.push(tree(&head, true));
            let step = drive(&mut list);
            if round == 3 {
                // max_attempts is 2: the third conflict is the cap.
                assert_eq!(step.decision, Decision::Blocked(Blocked::AttemptCap));
                assert_eq!(entered(&list), before, "the cap enters no further instance");
                return;
            }
            assert_eq!(step.decision, Decision::Spawn, "round {round}");
            assert_eq!(
                reserved(&list, "t2").last().unwrap().1,
                "Retry",
                "round {round}"
            );
            let c = alloc::format!("c-t2-{round}");
            publish(&mut list, "t2", &c, &head);
            drive(&mut list);
            verified(&mut list, "t2", &c, "green");
            assert_eq!(drive(&mut list).decision, Decision::Merge, "round {round}");
        }
    }

    /// P8: rework rounds are counted per branch; a verify error is
    /// `@blocked` and consumes no round.
    #[test]
    fn rework_rounds_are_per_branch_and_a_verify_error_takes_none() {
        let mut list = to_fan_out();
        // review_rounds_max 2: each branch fails twice (4 rounds in all).
        for round in 1..=2u64 {
            for t in ["t1", "t2"] {
                let c = alloc::format!("bad-{t}-{round}");
                publish(&mut list, t, &c, "s1");
                drive(&mut list);
                verified(&mut list, t, &c, "fail");
                let step = drive(&mut list);
                assert_ne!(
                    step.decision,
                    Decision::Blocked(Blocked::ReworkCap),
                    "{t} round {round}"
                );
            }
        }
        let rounds: Vec<(Option<String>, Option<u64>)> = records(&list)
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::EdgeTaken(e) if e.class == crate::record::EdgeClass::Rework => {
                    Some((e.collector.clone(), e.round))
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            rounds,
            [
                (Some("fan_out[t1]/work".into()), Some(1)),
                (Some("fan_out[t2]/work".into()), Some(1)),
                (Some("fan_out[t1]/work".into()), Some(2)),
                (Some("fan_out[t2]/work".into()), Some(2))
            ]
        );
        // A third red on t1 alone is t1's cap, not t2's.
        publish(&mut list, "t1", "bad-t1-3", "s1");
        drive(&mut list);
        verified(&mut list, "t1", "bad-t1-3", "fail");
        assert_eq!(
            drive(&mut list).decision,
            Decision::Blocked(Blocked::ReworkCap)
        );
        assert_eq!(fold(&records(&list)).blocked_task().as_deref(), Some("t1"));

        // An environment error: graph_declared on that instance, no round.
        let mut list = to_fan_out();
        publish(&mut list, "t1", "c1", "s1");
        drive(&mut list);
        verified(&mut list, "t1", "c1", "error");
        let step = drive(&mut list);
        assert_eq!(
            step.decision,
            Decision::Blocked(Blocked::GraphDeclared {
                node: "fan_out[t1]/verify".into(),
                key: "error".into()
            })
        );
        assert!(
            !records(&list)
                .iter()
                .any(|r| matches!(&r.payload, Payload::EdgeTaken(e)
            if e.class == crate::record::EdgeClass::Rework))
        );
        assert_eq!(reserved(&list, "t1").len(), 1);
        // The environment returns: the same candidate verifies green.
        verified(&mut list, "t1", "c1", "green");
        assert_eq!(drive(&mut list).decision, Decision::Spawn);
    }

    /// Mutation guard (M-1/M-5): a fan-out branch's verify result that is
    /// neither green nor a rework `fail` never settles as green — an
    /// unavailable gate and an invalid receipt each hold their own block
    /// and consume neither a rework round nor an attempt.
    #[test]
    fn a_branch_verify_that_is_unavailable_or_invalid_blocks_and_consumes_nothing() {
        for (result, reason, expected) in [
            ("unavailable", None, Blocked::GateUnavailable),
            ("invalid", Some("checkout_changed"), Blocked::VerifyInvalid),
            (
                "invalid",
                Some("metadata_changed"),
                Blocked::RepoMetadataTampered,
            ),
        ] {
            let mut list = to_fan_out();
            publish(&mut list, "t1", "c1", "s1");
            drive(&mut list);
            let n = attempt(&list, "t1");
            let mut payload = json!({"sha": "c1", "tree_hash": "Tc1", "result": result,
                                     "stack_id": "default", "flaky": false});
            if let Some(r) = reason {
                payload["reason"] = json!(r);
            }
            list.push(rec("evidence.verify", payload, Some("t1"), Some(n)));
            let step = drive(&mut list);
            assert_eq!(
                step.decision,
                Decision::Blocked(expected),
                "{result} {reason:?}"
            );
            assert!(
                !records(&list).iter().any(|r| matches!(&r.payload,
                    Payload::EdgeTaken(e) if e.class == crate::record::EdgeClass::Rework)),
                "{result} {reason:?}"
            );
            assert_eq!(reserved(&list, "t1").len(), 1, "{result} {reason:?}");
        }
    }

    /// No agent marks a task complete: the exit needs the green receipt of
    /// exactly the published candidate and tree.
    #[test]
    fn the_exit_needs_a_green_receipt_of_exactly_the_published_candidate() {
        let mut list = to_fan_out();
        publish(&mut list, "t1", "c1", "s1");
        drive(&mut list);
        // A receipt for another tree of the same sha, or for another sha.
        list.push(rec(
            "evidence.verify",
            json!({"sha": "c1", "tree_hash": "Tother", "result": "green",
            "stack_id": "default", "flaky": false}),
            Some("t1"),
            Some(1),
        ));
        list.push(rec(
            "evidence.verify",
            json!({"sha": "c9", "tree_hash": "Tc9", "result": "green",
            "stack_id": "default", "flaky": false}),
            Some("t1"),
            Some(1),
        ));
        let step = drive(&mut list);
        assert!(
            matches!(step.decision, Decision::Verify { ref sha, .. } if sha == "c1"),
            "{:?}",
            step.decision
        );
        assert!(
            !records(&list)
                .iter()
                .any(|r| matches!(r.payload, Payload::TaskEvidenced(_)))
        );
    }

    /// While integrating, a recorded merge not yet moved or checked out is
    /// the controller's own pending step only as a CLEAN observation of the
    /// previous head (the observer describes the previous head's tree so);
    /// any dirty observation, at either head, is `int_moved` (a user's bytes
    /// in the workspace are no step of the controller's).
    #[test]
    fn a_dirty_observation_during_integration_is_int_moved_a_clean_previous_head_is_not() {
        let mut list = to_fan_out();
        for t in ["t1", "t2"] {
            let c = alloc::format!("c-{t}");
            publish(&mut list, t, &c, "s1");
            drive(&mut list);
            verified(&mut list, t, &c, "green");
            drive(&mut list);
        }
        assert_eq!(drive(&mut list).decision, Decision::Merge);
        list.push(rec(
            "integration.merged",
            json!({"sha": "c-t1"}),
            Some("t1"),
            Some(1),
        ));
        for (sha, clean, blocked) in [
            ("s1", true, false),
            ("s1", false, true),
            ("c-t1", false, true),
            ("s1", true, false),
        ] {
            list.push(tree(sha, clean));
            let decision = drive(&mut list).decision;
            if blocked {
                assert_eq!(
                    decision,
                    Decision::Blocked(Blocked::IntMoved),
                    "{sha} {clean}"
                );
            } else {
                assert_eq!(decision, Decision::Merge, "{sha} {clean}");
            }
        }
        // Observed clean at the recorded head: the next branch is merged.
        list.push(tree("c-t1", true));
        assert_eq!(drive(&mut list).decision, Decision::Merge);
        assert_eq!(
            fold(&records(&list))
                .integrate_job()
                .and_then(|j| j.next)
                .map(|n| n.0),
            Some("t2".into())
        );
    }

    /// F10: the int ws observed elsewhere than the recorded head blocks.
    #[test]
    fn a_moved_integration_head_is_int_moved_during_fan_out() {
        let mut list = to_fan_out();
        list.push(tree("host", true));
        assert_eq!(
            drive(&mut list).decision,
            Decision::Blocked(Blocked::IntMoved)
        );
        list.push(tree("s1", true));
        assert_eq!(drive(&mut list).decision, Decision::Spawn);
    }

    fn seal_custom(recs: &[Map<String, Value>]) -> Decision {
        let mut bytes = seal_genesis(RUN, recs[0].clone()).unwrap();
        for item in &recs[1..] {
            let line = seal_next(&bytes, RUN, item.clone()).unwrap();
            bytes.extend_from_slice(&line);
        }
        next(&bytes, RUN)
    }

    #[test]
    fn custom_graph_definition_runs_and_enforces_v14_rework_cap() {
        let mut custom = graph::core_stage1();
        custom.id = "custom-v2".into();
        custom.version = 1;
        for n in &mut custom.nodes {
            if n.name == "work" {
                n.rounds_max = Some(graph::Rounds::Fixed(2));
            }
        }
        let exp = graph::expand(&custom);
        assert!(graph::validate(&exp, None).is_empty());
        let def = custom.to_value();
        let digest = exp.digest();

        let mut recs = vec![
            rec(
                "run.created",
                json!({
                    "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                    "prompt_protocol_digest": "d", "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "c"}, "security_digest": "S"
                }),
                None,
                None,
            ),
            rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                    "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                    "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]},
                    "verify": {"rerun_on_fail": 0}, "changed_paths_max": 4096
                }),
                None,
                None,
            ),
            rec(
                "bundle.pinned",
                json!({
                    "graph": {
                        "id": "custom-v2", "version": 1, "digest_source": "s",
                        "digest_expanded": digest, "treatment_digest": "t",
                        "subgraphs": {}, "node_types": {}, "prompts": {},
                        "loader_format": "1", "source": null,
                        "eval_status": "candidate", "selected_by": "explicit",
                        "definition": def
                    },
                    "team": null, "skills": {}, "skills_placements": {},
                    "profile": {
                        "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                    "provision_root": ".", "depends_on": [],
                                    "gates_always": false, "selected_by": "explicit",
                                    "overrides_team": false, "digest": "p",
                                    "ignored_overrides": [], "signals": []}],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d"
                    }
                }),
                None,
                None,
            ),
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "work", "kind": "agent_step", "scope": "run", "cause": "start", "inputs": {}}),
                None,
                None,
            ),
            rec(
                "spec.baselined",
                json!({
                    "rev": 1, "cause": "initial", "artifact_path": ".agent-flow/spec.md",
                    "artifact_digest": "d",
                    "items": [{"spec_id": "S1", "requirement": "t", "verifier": {"kind": "manual"}}]
                }),
                None,
                None,
            ),
            rec(
                "plan.validated",
                json!({
                    "rev": 1, "cause": "initial", "spec_rev": 1,
                    "tasks": [{"task_id": "t1", "def_digest": "d"}]
                }),
                None,
                None,
            ),
            rec(
                "attempt.reserved",
                json!({"task": "t1", "attempt": 1, "nonce": "n", "cause": "initial"}),
                Some("t1"),
                Some(1),
            ),
        ];

        for (idx, sha) in ["sha1", "sha2", "sha3"].into_iter().enumerate() {
            let from_inv = alloc::format!("i{}", idx * 2 + 1);
            let verify_inv = alloc::format!("i{}", idx * 2 + 2);
            recs.push(tree(sha, true));
            recs.push(rec(
                "edge.taken",
                json!({
                    "from_invocation": from_inv, "key": "exited", "to_path": "verify",
                    "to_invocation": verify_inv, "class": "forward", "facts": [],
                    "inputs": {}, "kit_version": "x"
                }),
                None,
                None,
            ));
            recs.push(rec(
                "evidence.verify",
                json!({
                    "sha": sha, "tree_hash": alloc::format!("T{sha}"), "stack_id": "default", "result": "fail",
                    "flaky": false
                }),
                None,
                None,
            ));
            let decision = seal_custom(&recs);
            if idx < 2 {
                assert_eq!(
                    decision,
                    Decision::Advance {
                        node: "verify".into(),
                        key: "fail".into(),
                        to: "work".into()
                    },
                    "round {}",
                    idx + 1
                );
                let next_inv = alloc::format!("i{}", idx * 2 + 3);
                recs.push(rec(
                    "edge.taken",
                    json!({
                        "from_invocation": verify_inv, "key": "fail", "to_path": "work",
                        "to_invocation": next_inv, "class": "rework",
                        "collector": "work", "round": idx + 1, "facts": [],
                        "inputs": {}, "kit_version": "x"
                    }),
                    None,
                    None,
                ));
            } else {
                assert_eq!(decision, Decision::Blocked(Blocked::ReworkCap));
            }
        }
    }

    #[test]
    fn tampered_custom_graph_definition_blocks_bundle_invalid() {
        let mut custom = graph::core_stage1();
        custom.id = "custom-v2".into();
        let good_exp = graph::expand(&custom);

        let build_and_eval = |id: &str, version: u64, digest: String, def: Value| -> Decision {
            let recs = vec![
                rec(
                    "run.created",
                    json!({
                        "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                        "prompt_protocol_digest": "d", "providers": [],
                        "host_compat": {"host": "claude", "registered": true, "roles": []},
                        "enforcement": "none", "integration_base_oid": "a",
                        "cost": {"coverage": "c"}, "security_digest": "S"
                    }),
                    None,
                    None,
                ),
                rec(
                    "policy.pinned",
                    json!({
                        "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                        "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                        "max_node_invocations": null,
                        "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]},
                        "verify": {"rerun_on_fail": 1}, "changed_paths_max": 4096
                    }),
                    None,
                    None,
                ),
                rec(
                    "bundle.pinned",
                    json!({
                        "graph": {
                            "id": id, "version": version, "digest_source": "s",
                            "digest_expanded": digest, "treatment_digest": "t",
                            "subgraphs": {}, "node_types": {}, "prompts": {},
                            "loader_format": "1", "source": null,
                            "eval_status": "candidate", "selected_by": "explicit",
                            "definition": def
                        },
                        "team": null, "skills": {}, "skills_placements": {},
                        "profile": {
                            "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                        "provision_root": ".", "depends_on": [],
                                        "gates_always": false, "selected_by": "explicit",
                                        "overrides_team": false, "digest": "p",
                                    "ignored_overrides": [], "signals": []}],
                            "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                            "detect_rules_digest": "d",
                            "stacks_declaration_digest": "d",
                            "effective_digest": "d"
                        }
                    }),
                    None,
                    None,
                ),
                rec(
                    "node.entered",
                    json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run", "cause": "start", "inputs": {}}),
                    None,
                    None,
                ),
            ];
            seal_custom(&recs)
        };

        assert_eq!(
            build_and_eval("custom-v2", 1, "0".repeat(64), custom.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut fwd_cycle = custom.clone();
        for e in &mut fwd_cycle.edges {
            if e.from == "review" && e.key == "approve" {
                e.to = "work".into();
            }
        }
        let fwd_digest = graph::expand(&fwd_cycle).digest();
        assert_eq!(
            build_and_eval("custom-v2", 1, fwd_digest, fwd_cycle.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut ci_watch = custom.clone();
        ci_watch.nodes.push(graph::Node {
            name: "watch".into(),
            kind: graph::Kind::CiWatch,
            phase: Some("verifying".into()),
            scope: graph::Scope::Run,
            collector: false,
            rounds_max: None,
            params: serde_json::Map::new(),
            requires: None,
        });
        let ci_digest = graph::expand(&ci_watch).digest();
        assert_eq!(
            build_and_eval("custom-v2", 1, ci_digest, ci_watch.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut reserved_prompt = custom.clone();
        for n in &mut reserved_prompt.nodes {
            if n.name == "work" {
                n.params
                    .insert("prompt_ref".into(), json!(graph::RESERVED_PROMPT_REF));
            }
        }
        let rp_digest = graph::expand(&reserved_prompt).digest();
        assert_eq!(
            build_and_eval("custom-v2", 1, rp_digest, reserved_prompt.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        assert_eq!(
            build_and_eval("other-id", 1, good_exp.digest(), custom.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut spoofed = custom.clone();
        spoofed.id = "core-stage1".into();
        let spoofed_digest = graph::expand(&spoofed).digest();
        assert_eq!(
            build_and_eval("core-stage1", 1, spoofed_digest, spoofed.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut bad_verify_err = custom.clone();
        for e in &mut bad_verify_err.edges {
            if e.from == "verify" && e.key == "error" {
                e.to = "work".into();
            }
        }
        let ve_digest = graph::expand(&bad_verify_err).digest();
        assert_eq!(
            build_and_eval("custom-v2", 1, ve_digest, bad_verify_err.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut bad_prompt = custom.clone();
        for n in &mut bad_prompt.nodes {
            if n.name == "work" {
                n.params
                    .insert("prompt_ref".into(), json!("composition.yaml"));
            }
        }
        let bp_digest = graph::expand(&bad_prompt).digest();
        assert_eq!(
            build_and_eval("custom-v2", 1, bp_digest, bad_prompt.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut unwired_skills = custom.clone();
        for n in &mut unwired_skills.nodes {
            if n.name == "work" {
                n.params.insert("skills".into(), json!(["foo"]));
            }
        }
        let sk_digest = graph::expand(&unwired_skills).digest();
        assert_eq!(
            build_and_eval("custom-v2", 1, sk_digest, unwired_skills.to_value()),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let mut top_unsupported = custom.to_value();
        top_unsupported["requires_profile"] = json!({"gates": ["test"]});
        assert_eq!(
            build_and_eval("custom-v2", 1, good_exp.digest(), top_unsupported),
            Decision::Blocked(Blocked::BundleInvalid)
        );

        let high_policy_recs = vec![
            rec(
                "run.created",
                json!({
                    "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                    "prompt_protocol_digest": "d", "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "c"}, "security_digest": "S"
                }),
                None,
                None,
            ),
            rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 11,
                    "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                    "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]},
                    "verify": {"rerun_on_fail": 0}, "changed_paths_max": 4096
                }),
                None,
                None,
            ),
            rec(
                "bundle.pinned",
                json!({
                    "graph": {
                        "id": "custom-v2", "version": 1, "digest_source": "s",
                        "digest_expanded": good_exp.digest(), "treatment_digest": "t",
                        "subgraphs": {}, "node_types": {}, "prompts": {},
                        "loader_format": "1", "source": null,
                        "eval_status": "candidate", "selected_by": "explicit",
                        "definition": custom.to_value()
                    },
                    "team": null, "skills": {}, "skills_placements": {},
                    "profile": {
                        "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                    "provision_root": ".", "depends_on": [],
                                    "gates_always": false, "selected_by": "explicit",
                                    "overrides_team": false, "digest": "p",
                                    "ignored_overrides": [], "signals": []}],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d"
                    }
                }),
                None,
                None,
            ),
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run", "cause": "start", "inputs": {}}),
                None,
                None,
            ),
        ];
        assert_eq!(
            seal_custom(&high_policy_recs),
            Decision::Blocked(Blocked::BundleInvalid)
        );
    }

    #[test]
    fn second_agent_step_requires_fresh_commit_after_prior_agent_step() {
        let mut custom = graph::core_stage1();
        custom.id = "two-phase".into();
        custom.nodes.push(graph::Node {
            name: "design".into(),
            kind: graph::Kind::AgentStep,
            phase: Some("executing".into()),
            scope: graph::Scope::Run,
            collector: false,
            rounds_max: None,
            params: serde_json::from_value(json!({
                "workspace": "integration",
                "prompt_ref": "prompts/design.md"
            }))
            .unwrap(),
            requires: None,
        });
        for e in &mut custom.edges {
            if e.from == "plan" && e.key == "validated" {
                e.to = "design".into();
            }
        }
        custom.edges.push(graph::Edge {
            from: "design".into(),
            key: "exited".into(),
            to: "work".into(),
        });
        let exp = graph::expand(&custom);
        assert_eq!(graph::validate_custom(&exp, None), Vec::new());

        let mut recs = vec![
            rec(
                "run.created",
                json!({
                    "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                    "prompt_protocol_digest": "d", "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "c"}, "security_digest": "S"
                }),
                None,
                None,
            ),
            rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                    "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                    "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]},
                    "verify": {"rerun_on_fail": 0}, "changed_paths_max": 4096
                }),
                None,
                None,
            ),
            rec(
                "bundle.pinned",
                json!({
                    "graph": {
                        "id": "two-phase", "version": 1, "digest_source": "s",
                        "digest_expanded": exp.digest(), "treatment_digest": "t",
                        "subgraphs": {}, "node_types": {}, "prompts": {},
                        "loader_format": "1", "source": null,
                        "eval_status": "candidate", "selected_by": "explicit",
                        "definition": custom.to_value()
                    },
                    "team": null, "skills": {}, "skills_placements": {},
                    "profile": {
                        "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                    "provision_root": ".", "depends_on": [],
                                    "gates_always": false, "selected_by": "explicit",
                                    "overrides_team": false, "digest": "p",
                                    "ignored_overrides": [], "signals": []}],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d"
                    }
                }),
                None,
                None,
            ),
            rec(
                "node.entered",
                json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run", "cause": "start", "inputs": {}}),
                None,
                None,
            ),
            rec(
                "attempt.reserved",
                json!({"task": "t1", "attempt": 1, "nonce": "n1", "cause": "initial"}),
                Some("t1"),
                Some(1),
            ),
            rec(
                "spec.baselined",
                json!({
                    "rev": 1, "cause": "initial", "artifact_path": ".agent-flow/spec.md",
                    "artifact_digest": "d",
                    "items": [{"spec_id": "S1", "requirement": "req", "verifier": {"kind": "manual", "target": null}}]
                }),
                None,
                None,
            ),
            rec(
                "edge.taken",
                json!({
                    "from_invocation": "i1", "key": "baselined", "to_path": "plan",
                    "to_invocation": "i2", "class": "forward", "facts": [6],
                    "inputs": {"spec.baselined": 6}, "kit_version": "x"
                }),
                None,
                None,
            ),
            rec(
                "plan.validated",
                json!({"rev": 1, "cause": "initial", "spec_rev": 1, "tasks": []}),
                None,
                None,
            ),
            rec(
                "edge.taken",
                json!({
                    "from_invocation": "i2", "key": "validated", "to_path": "design",
                    "to_invocation": "i3", "class": "forward", "facts": [8],
                    "inputs": {"spec.baselined": 6, "plan.validated": 8}, "kit_version": "x"
                }),
                None,
                None,
            ),
            tree("design-sha-1", true),
        ];
        assert_eq!(
            seal_custom(&recs),
            Decision::Advance {
                node: "design".into(),
                key: "exited".into(),
                to: "work".into(),
            }
        );

        recs.push(rec(
            "edge.taken",
            json!({
                "from_invocation": "i3", "key": "exited", "to_path": "work",
                "to_invocation": "i4", "class": "forward", "facts": [10],
                "inputs": {"spec.baselined": 6, "plan.validated": 8}, "kit_version": "x"
            }),
            None,
            None,
        ));
        assert_eq!(seal_custom(&recs), Decision::Spawn);

        recs.push(rec(
            "attempt.reserved",
            json!({"task": "t1", "attempt": 2, "nonce": "n2", "cause": "initial"}),
            Some("t1"),
            Some(2),
        ));
        assert_eq!(seal_custom(&recs), Decision::Render);

        recs.push(tree("work-sha-2", true));
        assert_eq!(
            seal_custom(&recs),
            Decision::Advance {
                node: "work".into(),
                key: "exited".into(),
                to: "verify".into(),
            }
        );
    }

    #[test]
    fn a_blocked_verify_is_known_by_its_kind_in_the_pinned_graph() {
        let mut custom = graph::core_stage1();
        custom.id = "renamed".into();
        for n in custom.nodes.iter_mut().filter(|n| n.name == "verify") {
            n.name = "check_build".into();
        }
        for n in custom.nodes.iter_mut().filter(|n| n.name == "spec_check") {
            n.name = "verify".into();
        }
        for e in &mut custom.edges {
            for end in [&mut e.from, &mut e.to] {
                match end.as_str() {
                    "verify" => *end = "check_build".into(),
                    "spec_check" => *end = "verify".into(),
                    _ => {}
                }
            }
        }
        assert_eq!(
            graph::validate_custom(&graph::expand(&custom), None),
            Vec::new()
        );
        let pinned = |g: &graph::Graph, definition: bool| {
            let mut pin = json!({
                "id": g.id, "version": g.version, "digest_source": "s",
                "digest_expanded": graph::expand(g).digest(), "treatment_digest": "t",
                "subgraphs": {}, "node_types": {}, "prompts": {},
                "loader_format": "1", "source": null,
                "eval_status": "candidate", "selected_by": "explicit"
            });
            if definition {
                pin["definition"] = g.to_value();
            }
            let recs = [
                rec(
                    "run.created",
                    json!({
                        "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                        "prompt_protocol_digest": "d", "providers": [],
                        "host_compat": {"host": "claude", "registered": true, "roles": []},
                        "enforcement": "none", "integration_base_oid": "a",
                        "cost": {"coverage": "c"}, "security_digest": "S"
                    }),
                    None,
                    None,
                ),
                rec(
                    "bundle.pinned",
                    json!({
                        "graph": pin,
                        "team": null, "skills": {}, "skills_placements": {},
                        "profile": {
                            "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                        "provision_root": ".", "depends_on": [],
                                        "gates_always": false, "selected_by": "explicit",
                                        "overrides_team": false, "digest": "p",
                                        "ignored_overrides": [], "signals": []}],
                            "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                            "detect_rules_digest": "d",
                            "stacks_declaration_digest": "d",
                            "effective_digest": "d"
                        }
                    }),
                    None,
                    None,
                ),
            ];
            let mut bytes = seal_genesis(RUN, recs[0].clone()).unwrap();
            let line = seal_next(&bytes, RUN, recs[1].clone()).unwrap();
            bytes.extend_from_slice(&line);
            read(&bytes, RUN).ledger.records
        };
        let blocked = |node: &str, key: &str| {
            Decision::Blocked(Blocked::GraphDeclared {
                node: node.into(),
                key: key.into(),
            })
        };

        let renamed = pinned(&custom, true);
        assert!(verify_error_blocked(
            &renamed,
            &blocked("check_build", "error")
        ));
        assert!(!verify_error_blocked(
            &renamed,
            &blocked("check_build", "fail")
        ));
        assert!(!verify_error_blocked(&renamed, &blocked("verify", "error")));
        assert!(!verify_error_blocked(&renamed, &blocked("absent", "error")));
        assert!(!verify_error_blocked(&renamed, &Decision::Render));

        let core = pinned(&graph::core_stage1(), false);
        assert!(verify_error_blocked(&core, &blocked("verify", "error")));
        for fan_out in [graph::parallel_stage1(), graph::orchestrate_stage1()] {
            let records = pinned(&fan_out, false);
            assert!(verify_error_blocked(
                &records,
                &blocked("verify_run", "error")
            ));
            assert!(!verify_error_blocked(
                &records,
                &blocked("fan_out[t1]/verify", "error")
            ));
        }
    }

    #[test]
    fn worker_self_approval_never_advances_approval_gate() {
        let fo = graph::figure_out_stage1();
        let digest = graph::expand(&fo).digest();
        let recs = vec![
            rec(
                "run.created",
                json!({
                    "kit_version": "x", "render_format": "r", "pricing_digest": "d",
                    "prompt_protocol_digest": "d", "providers": [],
                    "host_compat": {"host": "claude", "registered": true, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "c"}, "security_digest": "S"
                }),
                None,
                None,
            ),
            rec(
                "policy.pinned",
                json!({
                    "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
                    "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                    "max_node_invocations": null,
                    "provider_retry": {"max": 3, "backoff_s": [30, 120, 600]},
                    "verify": {"rerun_on_fail": 0}, "changed_paths_max": 4096
                }),
                None,
                None,
            ),
            rec(
                "bundle.pinned",
                json!({
                    "graph": {
                        "id": "figure-out", "version": 1, "digest_source": "s",
                        "digest_expanded": digest, "treatment_digest": "t",
                        "subgraphs": {}, "node_types": {}, "prompts": {},
                        "loader_format": "1", "source": null,
                        "eval_status": "candidate", "selected_by": "explicit"
                    },
                    "team": null, "skills": {}, "skills_placements": {},
                    "profile": {
                        "stacks": [{"id": "default", "profile": "generic", "root": ".",
                                    "provision_root": ".", "depends_on": [],
                                    "gates_always": false, "selected_by": "explicit",
                                    "overrides_team": false, "digest": "p",
                                    "ignored_overrides": [], "signals": []}],
                        "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                        "detect_rules_digest": "d",
                        "stacks_declaration_digest": "d",
                        "effective_digest": "d"
                    }
                }),
                None,
                None,
            ),
            rec(
                "evidence.findings",
                json!({
                    "node_invocation": "i2", "sha": "sha1", "blob_oid": "b1",
                    "bytes": 10, "sha256": "f".repeat(64), "outside_paths": 0, "unbound": []
                }),
                None,
                None,
            ),
            rec(
                "edge.taken",
                json!({
                    "from_invocation": "i2", "key": "bound", "to_path": "decide",
                    "to_invocation": "i3", "class": "forward", "facts": [4],
                    "inputs": {}, "kit_version": "x"
                }),
                None,
                None,
            ),
            rec(
                "approval.findings",
                json!({
                    "node_invocation": "i3", "display_sha256": "f".repeat(64),
                    "decision": "approve",
                    "authorized_by": {"kind": "worker", "channel": "worker"},
                    "recorded_by": {"kind": "agent"}
                }),
                None,
                None,
            ),
        ];
        assert_eq!(
            seal_custom(&recs),
            Decision::Wait {
                on: WaitOn::UserDecisionPending
            }
        );
    }
}

#[cfg(test)]
mod revision_interleavings;

#[cfg(test)]
mod fresh_reentry;
