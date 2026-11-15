//! A wider exhaustive walk over the same two-task fan-out (pre-registration `HARNESS-PREREG.md` §1, §2, §4): the
//! outcomes of the branch workers (a provider error that closes a generation Unknown, a context limit that fails it,
//! a clean exit), a leader status edit and its approval, the user moving the integration workspace and restoring it,
//! and a second SPEC revision, each as a scenario of its own on top of the SPEC `Edit`/`Confirm` of the base walk.
//!
//! The walk is an explicit breadth-first search over normalized states. A state is its ledger without `seq`, `ts`
//! and `hash` plus the world's bookkeeping that shapes the future (the events used, the outcome of each generation, a
//! moved integration workspace); two orderings that reach the same state are one node, and the first path that
//! reached it is kept for messages. Every node is checked with the invariants of the base walk plus:
//!
//! - P1 — a state `recovery::of_decision` marks abort-only reaches no `run.done` by any continuation that never uses
//!   a new SPEC edit (a backward fixpoint over the edge graph; a state where only an edit is left is evaluated by
//!   completing it as a leaf);
//! - P2 — `State::provider_closed` and the fan_out instance (`instance_work`) agree on which branch a worker's
//!   provider error closed;
//! - the end of every ordering is `run.done`, or abort-only `unknown_unresolved`.
//!
//! Post-hoc additions (PREREG §6.4, post-hoc), each a differential of a product function against an independent
//! re-reading of the ledger, checked at every state and every crash prefix:
//!
//! - P3 — `State::generation_kept` equals a copy of the harness's own collection rule over the rows (PF §10.3
//!   결정 1 (§10.4 구현 기록)). A copy-differential (mutation/regression pin: the oracle is a copy of the harness's
//!   `World::kept`/`task_base`; a rule error shared by both copies passes);
//! - P4 — `State::cancel_due` equals the deferred rotations allocated before the latest confirmation (PF §10.3
//!   결정 2 (§10.4 구현 기록)). In the reached states every deferred rotation is allocated before the latest
//!   confirmation, so the confirmation filter is never exercised; P4 pins `cancel_due` = `deferred_rotations`
//!   (product) once a confirmation exists, and empty before one;
//! - P2 (category) — each `provider_closed` category is the one of the worker's first provider-reported error
//!   (PF §10.5). A copy-differential like P3 (the oracle is the same first-provider-reported rule);
//! - S13 — a Decision that is blocked other than `unknown_unresolved` keeps its own class and exits in
//!   `recovery::of_decision` (PF §10.5 no-override rule; trusts `recovery::classify`, but pins the exits of
//!   `leader_status_drift` and `int_moved` independently, and an `unknown_unresolved` without a managed unknown).
//!
//! The `…_prefixes` tests re-run the walk and also cut the ledger at every record boundary of every edge (a crash
//! between any two records): the Decision is deterministic and equal to a fresh fold, P2 and INV-4 hold, and no
//! generation is both provider-error closed and published.

use super::*;
use alloc::collections::VecDeque;
use sha2::{Digest, Sha256};

const S2_NEW: &str = "task two adds its file under src/b, twice";

/// How a branch's first worker ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Outcome {
    /// Exit 0, a handoff.
    Ok,
    /// A provider error that consumes no attempt (`overloaded`): the generation is closed Unknown.
    Err,
    /// A provider error that consumes an attempt (`context_limit`): the generation is failed.
    Fail,
    /// The worker hit a non-consuming provider error (ground truth `Err`), but its supervisor died after writing
    /// only the first `k` (0..=3) of its three end records (scenario E; `k = 3`: everything written, the supervisor
    /// dies before anything collects it).
    CrashErr(u8),
    /// As `CrashErr`, with a consuming provider error (ground truth `Fail`).
    CrashFail(u8),
}

impl Outcome {
    /// `(ground truth, end records written, supervisor dies)` of an outcome that is not `Ok`.
    fn end_shape(self) -> (Outcome, usize, bool) {
        match self {
            Outcome::Err => (Outcome::Err, 3, false),
            Outcome::Fail => (Outcome::Fail, 3, false),
            Outcome::CrashErr(k) => (Outcome::Err, usize::from(k), true),
            Outcome::CrashFail(k) => (Outcome::Fail, usize::from(k), true),
            Outcome::Ok => unreachable!("an ok end has no error records"),
        }
    }
}

/// The events of the extended walk. Each kind happens at most once (the outcome is a variant of the kind).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Xe {
    /// The host edits the SPEC artifact and `continue` observes it.
    Edit,
    /// `af spec confirm` of that delta.
    Confirm,
    /// A second edit (of S2) after the first confirmation.
    Edit2,
    /// `af spec confirm` of the second delta (rev 3).
    Confirm2,
    /// Branch t1's / t2's first worker ends with an outcome.
    End1(Outcome),
    End2(Outcome),
    /// The collection of that generation (scenario A: an event; B/C/D: the controller does it at once).
    Pub1,
    Pub2,
    /// A leader status edit (`leader.observed{R2}`) and `continue --approve` of it.
    LeaderEdit,
    LeaderAck,
    /// The user moves the integration workspace off the recorded head, and restores it.
    IntDrift,
    IntRestore,
}

/// An event kind without its outcome: the key of "used".
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Slot {
    Edit,
    Confirm,
    Edit2,
    Confirm2,
    End1,
    End2,
    Pub1,
    Pub2,
    LeaderEdit,
    LeaderAck,
    IntDrift,
    IntRestore,
}

impl Xe {
    fn slot(self) -> Slot {
        match self {
            Xe::Edit => Slot::Edit,
            Xe::Confirm => Slot::Confirm,
            Xe::Edit2 => Slot::Edit2,
            Xe::Confirm2 => Slot::Confirm2,
            Xe::End1(_) => Slot::End1,
            Xe::End2(_) => Slot::End2,
            Xe::Pub1 => Slot::Pub1,
            Xe::Pub2 => Slot::Pub2,
            Xe::LeaderEdit => Slot::LeaderEdit,
            Xe::LeaderAck => Slot::LeaderAck,
            Xe::IntDrift => Slot::IntDrift,
            Xe::IntRestore => Slot::IntRestore,
        }
    }

    /// A new input (a SPEC edit, a leader status edit, the user moving the workspace), not a recovery action: P1's
    /// alphabet leaves it out, and INV-9 does not count it as a way out of a `resume_closed` state.
    fn is_input(self) -> bool {
        matches!(self, Xe::Edit | Xe::Edit2 | Xe::LeaderEdit | Xe::IntDrift)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scenario {
    A,
    B,
    C,
    D,
    /// A supervisor that dies after any number (0..=3) of its end records (PREREG §7).
    E,
    /// Scenario E without the supervisor crash: the rest of its space (`Edit`, `Confirm`, `End1 ∈ {Ok, Err}`, `End2`).
    EClean,
}

impl Scenario {
    fn events(self) -> Vec<Xe> {
        use Outcome::{Err, Fail, Ok};
        let mut e = vec![Xe::Edit, Xe::Confirm, Xe::End1(Ok), Xe::End1(Err)];
        match self {
            Scenario::A => e.extend([
                Xe::End1(Fail),
                Xe::End2(Ok),
                Xe::End2(Err),
                Xe::Pub1,
                Xe::Pub2,
            ]),
            Scenario::B => e.extend([Xe::End2(Ok), Xe::LeaderEdit, Xe::LeaderAck]),
            Scenario::C => e.extend([Xe::End2(Ok), Xe::IntDrift, Xe::IntRestore]),
            Scenario::D => e.extend([Xe::End2(Ok), Xe::Edit2, Xe::Confirm2]),
            Scenario::E => {
                e.extend((0..=3).map(|k| Xe::End1(Outcome::CrashErr(k))));
                e.extend((0..=3).map(|k| Xe::End1(Outcome::CrashFail(k))));
                e.push(Xe::End2(Ok));
            }
            Scenario::EClean => e.extend([Xe::End2(Ok)]),
        }
        e
    }

    /// Whether collection is an event (otherwise the controller collects a stopped generation at once).
    fn collects_by_event(self) -> bool {
        self == Scenario::A
    }
}

#[derive(Clone)]
struct XWorld {
    w: World,
    scenario: Scenario,
    used: BTreeSet<Slot>,
    path: Vec<Xe>,
    /// What each `(task, attempt)` worker really did (absent: ok): the ground truth the collection rule must never
    /// contradict (S10). The ledger shows only what the supervisor managed to write.
    truth: BTreeMap<(String, u64), Outcome>,
    /// A collector that refuses a generation with no `worker.exited` (scenario E's candidate rule).
    needs_exited: bool,
    /// The integration workspace is off the recorded head (the user's edit).
    drifted: bool,
    /// Supervisors that died `(task, attempt)`: their generation never gets a stop receipt afterwards.
    dead: BTreeSet<(String, u64)>,
    /// Write the supervisor's end records in the pre-A′ order (stop receipt, errors, `worker.exited`). Only the
    /// mutation check turns it on.
    old_order: bool,
}

fn rows_of<'a>(
    rows: &'a [Record],
    task: &'a str,
    attempt: u64,
) -> impl Iterator<Item = &'a Record> + 'a {
    rows.iter()
        .filter(move |r| r.task.as_deref() == Some(task) && r.attempt == Some(attempt))
}

/// Launched generations of `task` without a quiescent stop receipt, over a ledger prefix
/// (a non-quiescent stop proves nothing, as in `State::running_generation`).
fn running_in(rows: &[Record], task: &str) -> usize {
    rows.iter()
        .filter_map(|r| match &r.payload {
            Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task) => Some(a.attempt),
            _ => None,
        })
        .filter(|n| {
            !rows.iter().any(|r| {
                r.task.as_deref() == Some(task)
                    && matches!(&r.payload, Payload::ManagedStopped(s) if s.attempt == *n && s.quiescent)
            })
        })
        .count()
}

/// A `(task, attempt)` that has both a provider-reported worker `provider.error` and a `task.published`.
fn error_and_published(rows: &[Record]) -> Option<(String, u64)> {
    rows.iter().find_map(|r| match &r.payload {
        Payload::ProviderError(p) if p.kind == ProviderKind::Worker && p.provider_reported() => {
            let (task, n) = (r.task.as_deref()?, r.attempt?);
            rows_of(rows, task, n)
                .any(|q| matches!(q.payload, Payload::TaskPublished(_)))
                .then(|| (task.to_string(), n))
        }
        _ => None,
    })
}

fn plans_of(rows: &[Record]) -> Vec<(u64, crate::record::PlanValidated)> {
    rows.iter()
        .filter_map(|r| match &r.payload {
            Payload::PlanValidated(p) => Some((r.seq, p.clone())),
            _ => None,
        })
        .collect()
}

/// A copy of `World::task_base` over `rows` (independent of `State::task_base`).
fn task_base_oracle(
    plans: &[(u64, crate::record::PlanValidated)],
    plan_seq: u64,
    task: &str,
) -> Result<u64, String> {
    let Some(mut at) = plans.iter().position(|(s, _)| *s == plan_seq) else {
        return Err(format!("P3: plan seq {plan_seq} is not a plan.validated"));
    };
    loop {
        let (seq, p) = &plans[at];
        let kept = p
            .tasks
            .iter()
            .find(|t| t.task_id == task)
            .and_then(|t| t.unchanged_from_rev);
        let from = kept.and_then(|rev| plans[..at].iter().rposition(|(_, q)| q.rev == rev));
        match from {
            Some(i)
                if p.cause == crate::record::PlanCause::Revision
                    && p.spec_rev > plans[i].1.spec_rev =>
            {
                at = i;
            }
            _ => return Ok(*seq),
        }
    }
}

/// A copy of `World::kept` over `rows` (independent of `State::generation_kept`); `plans` and `latest` (the SPEC
/// rev `spec_latest` reads) are computed once per ledger by the caller.
fn kept_oracle(
    rows: &[Record],
    plans: &[(u64, crate::record::PlanValidated)],
    latest: Option<u64>,
    task: &str,
    launched: u64,
) -> Result<Option<bool>, String> {
    let later = rows.iter().any(|r| {
        r.seq > launched
            && matches!(
                r.payload,
                Payload::SpecDeltaConfirmed(_) | Payload::PlanValidated(_)
            )
    });
    if !later {
        return Ok(Some(true));
    }
    let (Some((seq, plan)), Some(rev)) = (plans.last(), latest) else {
        return Ok(None);
    };
    if plan.spec_rev != rev {
        return Ok(None);
    }
    Ok(Some(task_base_oracle(plans, *seq, task)? < launched))
}

/// The seq of the first `managed.allocated` of `task`/`n`.
fn alloc_seq(rows: &[Record], task: &str, n: u64) -> Option<u64> {
    rows.iter().find_map(|r| match &r.payload {
        Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task) && a.attempt == n => {
            Some(r.seq)
        }
        _ => None,
    })
}

/// P3: `generation_kept` of every launched generation equals the harness's collection rule (PF §10.3 결정 1 (§10.4 구현 기록)).
fn p3_check(state: &State) -> Result<(), String> {
    let rows = state.records();
    let plans = plans_of(rows);
    let latest = spec_latest(rows).map(|(rev, _)| rev);
    for r in rows {
        let (Payload::ManagedAllocated(_), Some(task)) = (&r.payload, r.task.as_deref()) else {
            continue;
        };
        let (got, want) = (
            state.generation_kept(task, r.seq),
            kept_oracle(rows, &plans, latest, task, r.seq)?,
        );
        if got != want {
            return Err(format!(
                "P3: generation_kept({task}, {}) = {got:?}, the collection rule says {want:?}",
                r.seq
            ));
        }
    }
    Ok(())
}

/// P4: `cancel_due` is the deferred rotations launched before the latest confirmation (PF §10.3 결정 2 (§10.4 구현 기록)).
fn p4_check(state: &State) -> Result<(), String> {
    let rows = state.records();
    let confirm = rows
        .iter()
        .rev()
        .find(|r| matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
        .map(|r| r.seq);
    let want: BTreeSet<(String, u64)> = match confirm {
        None => BTreeSet::new(),
        Some(c) => state
            .deferred_rotations()
            .into_iter()
            .filter(|(t, n)| alloc_seq(rows, t, *n).is_some_and(|a| a < c))
            .collect(),
    };
    let got: BTreeSet<(String, u64)> = state.cancel_due().into_iter().collect();
    if got != want {
        return Err(format!(
            "P4: cancel_due {got:?} differs from the deferred rotations launched before the latest confirmation {want:?}"
        ));
    }
    Ok(())
}

/// P2 (category): each `provider_closed` category is the one of the worker's provider-reported error (PF §10.5).
fn p2_category_check(state: &State) -> Result<(), String> {
    let rows = state.records();
    for (t, n, category) in state.provider_closed() {
        let want = rows_of(rows, &t, n)
            .find_map(|r| match &r.payload {
                Payload::ProviderError(p)
                    if p.kind == ProviderKind::Worker && p.provider_reported() =>
                {
                    Some(p.category)
                }
                _ => None,
            })
            .unwrap_or(crate::taxonomy::ProviderCategory::Unknown);
        if category != want {
            return Err(format!(
                "P2: provider_closed {t}/{n} category {category:?}, the ledger's worker error says {want:?}"
            ));
        }
    }
    Ok(())
}

/// S13: a blocked Decision other than `unknown_unresolved` keeps its own class and exits (PF §10.5).
fn s13_check(state: &State) -> Result<(), String> {
    let decision = state.decide();
    let Decision::Blocked(b) = &decision else {
        return Ok(());
    };
    if *b == Blocked::UnknownUnresolved {
        if recovery::managed_unknown(state.records()) {
            return Ok(());
        }
        let (class, exits) = recovery::classify(b, false);
        let want = Some((class, exits.to_vec()));
        let got = recovery::of_decision(state.records(), &decision);
        if got != want {
            return Err(format!(
                "S13: of_decision of unknown_unresolved without a managed unknown is {got:?}, classify says {want:?}"
            ));
        }
        return Ok(());
    }
    let acks_left = *b == Blocked::RevisionCap && state.revision_ack_due().is_some();
    let (class, exits) = recovery::classify(b, acks_left);
    let want = Some((class, exits.to_vec()));
    let got = recovery::of_decision(state.records(), &decision);
    if got != want {
        return Err(format!(
            "S13: of_decision of {b:?} is {got:?}, its own class and exits are {want:?}"
        ));
    }
    // Independent of `classify`: parallel-fanout.md §10.5 (line 378: `leader_status_drift` is `[approve, git]`) and
    // §3.7 (line 234: `int_moved` is re-evaluating, exits `git`, `continue`); design §10.2 table: `leader_status_drift`
    // is re-evaluating with user approval (resume-closed).
    let pinned = match b {
        Blocked::LeaderStatusDrift => Some(vec![recovery::Exit::Approve, recovery::Exit::Git]),
        Blocked::IntMoved => Some(vec![recovery::Exit::Git, recovery::Exit::Continue]),
        _ => None,
    };
    if let Some(exits) = pinned
        && got != Some((recovery::Class::ResumeClosed, exits.clone()))
    {
        return Err(format!(
            "S13: of_decision of {b:?} is {got:?}, the design pins (ResumeClosed, {exits:?})"
        ));
    }
    Ok(())
}

/// The post-hoc differentials, at a state and at a prefix.
fn posthoc_check(state: &State) -> Result<(), String> {
    p3_check(state)?;
    p4_check(state)?;
    p2_category_check(state)?;
    s13_check(state)
}

/// P2: `provider_closed` and the fan_out instance of each task agree (`HARNESS-PREREG.md` §2).
fn p2_check(state: &State) -> Result<(), String> {
    let closed = state.provider_closed();
    let none = |why: &str| {
        if closed.is_empty() {
            Ok(())
        } else {
            Err(format!("P2: provider_closed {closed:?} {why}"))
        }
    };
    let Some((exp, policy, inv, node)) = state
        .fan_out_active()
        .filter(|(_, _, _, node)| node.kind == Kind::FanOut)
    else {
        return none("while no fan_out is active");
    };
    let (Some(sub), Some((plan_seq, tasks))) =
        (exp.subgraph_of(&node.name), state.bound_plan(&inv))
    else {
        return none("without a subgraph or a bound plan");
    };
    let fuel = policy
        .limits
        .max_node_invocations
        .map_or_else(|| exp.fuel_bound(&policy.limits), u64::from);
    let rows = state.records();
    for (t, n, _) in &closed {
        if !tasks.contains(t) {
            return Err(format!("P2: closed task {t} is not in the bound plan"));
        }
        let unknown = rows_of(rows, t, *n).any(|r| {
            matches!(&r.payload, Payload::TaskUnknown(u) if u.reason == UnknownReason::ProviderError)
        });
        if !unknown {
            return Err(format!(
                "P2: closed {t}/{n} has no task.unknown{{provider_error}}"
            ));
        }
        let latest = rows.iter().rev().find_map(|r| match &r.payload {
            Payload::AttemptReserved(a) if r.task.as_deref() == Some(t) => Some(a.attempt),
            _ => None,
        });
        // (`resolved` is redundant with `provider_closed`'s own filter; the differential keeps it as a guard.)
        let resolved = rows_of(rows, t, *n).any(|r| {
            matches!(
                r.payload,
                Payload::TaskPublished(_) | Payload::TaskFailed(_)
            )
        });
        let cancelled = rows.iter().any(|r| {
            matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == *t && c.attempt == *n)
        });
        if latest != Some(*n) || resolved || cancelled {
            return Err(format!(
                "P2: closed {t}/{n} is not its task's latest reserved attempt, or is published/failed/cancelled"
            ));
        }
    }
    for t in &tasks {
        let inst = state.instance(sub, &policy, &inv, &node.name, plan_seq, t, fuel);
        let blocked = matches!(inst, Inst::Blocked(Blocked::UnknownUnresolved));
        if closed.iter().any(|(ct, _, _)| ct == t) && !blocked {
            return Err(format!(
                "P2: provider_closed names {t} but its instance is not blocked unknown_unresolved"
            ));
        }
        if !blocked {
            continue;
        }
        let latest = rows.iter().rev().find_map(|r| match &r.payload {
            Payload::AttemptReserved(a) if r.task.as_deref() == Some(t) => Some(a.attempt),
            _ => None,
        });
        let Some(n) = latest else { continue };
        let unknown = rows_of(rows, t, n).any(|r| {
            matches!(&r.payload, Payload::TaskUnknown(u) if u.reason == UnknownReason::ProviderError)
        });
        let resolved = rows_of(rows, t, n).any(|r| {
            matches!(
                r.payload,
                Payload::TaskPublished(_) | Payload::TaskFailed(_)
            )
        });
        let cancelled = rows.iter().any(|r| {
            matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == *t && c.attempt == n)
        });
        if unknown
            && !resolved
            && !cancelled
            && !closed.iter().any(|(ct, cn, _)| ct == t && *cn == n)
        {
            return Err(format!(
                "P2: {t}/{n} is blocked unknown_unresolved with a provider_error unknown, yet provider_closed {closed:?} omits it"
            ));
        }
    }
    Ok(())
}

impl XWorld {
    fn start(scenario: Scenario, needs_exited: bool, old_order: bool) -> XWorld {
        let mut w = World::start();
        // The controller's SPEC commit and integration steps happen inline here (their crash split is covered by
        // the base walk).
        w.used.extend(EVENTS);
        let mut x = XWorld {
            w,
            scenario,
            used: BTreeSet::new(),
            path: Vec::new(),
            truth: BTreeMap::new(),
            needs_exited,
            drifted: false,
            dead: BTreeSet::new(),
            old_order,
        };
        x.leader_observed("R1");
        x.drive();
        x
    }

    fn replay(scenario: Scenario, needs_exited: bool, old_order: bool, path: &[Xe]) -> XWorld {
        let mut x = XWorld::start(scenario, needs_exited, old_order);
        for e in path {
            x.act(*e);
        }
        x
    }

    fn fail(&self, why: &str) -> ! {
        let tail: Vec<String> = self
            .w
            .rows()
            .iter()
            .rev()
            .take(24)
            .rev()
            .map(|r| {
                format!(
                    "{} {}{}",
                    r.seq,
                    r.kind,
                    r.task
                        .as_ref()
                        .map(|t| format!(" [{t}/{:?}]", r.attempt))
                        .unwrap_or_default()
                )
            })
            .collect();
        panic!(
            "{why} [scenario {:?}, ordering: {:?}]\n  decision: {:?}\n  ledger tail:\n    {}",
            self.scenario,
            self.path,
            self.w.state.decide(),
            tail.join("\n    ")
        )
    }

    /// The state's identity: its ledger without `seq`/`ts`/`hash` and the bookkeeping that shapes the future.
    fn key(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        for r in self.w.rows() {
            h.update(
                format!("{}|{:?}|{:?}|{:?}\n", r.kind, r.task, r.attempt, r.payload).as_bytes(),
            );
        }
        h.update(
            format!(
                "{:?}|{:?}|{}|{:?}",
                self.used, self.truth, self.drifted, self.dead
            )
            .as_bytes(),
        );
        h.finalize().into()
    }

    fn leader_observed(&mut self, report: &str) {
        let n = self
            .w
            .rows()
            .iter()
            .filter(|r| matches!(r.payload, Payload::LeaderObserved(_)))
            .count() as u64;
        self.w.push(
            "leader.observed",
            json!({"observation_seq": n + 1, "head": {"old": "l0", "new": "l0", "branch": "refs/heads/main"},
                   "status_paths": [], "security_digest": "S", "report_digest": report}),
            None,
            None,
        );
    }

    // --- the generations' ends and their collection -------------------------------------------------

    /// The supervisor's `worker.exited`.
    fn exited(&mut self, task: &str, n: u64, exit_code: Option<i64>, cause: &str) {
        self.w.push(
            "worker.exited",
            json!({"exit_code": exit_code, "cause": cause, "compactions": 0,
                   "spool": {"records": 0, "torn": 0, "dup": 0, "late": 0}}),
            Some(task),
            Some(n),
        );
    }

    /// A clean stop (or the end of a cancelled process group), in the supervisor's A′ order: `worker.exited`, then
    /// the stop receipt as the commit marker (the old order writes the receipt first).
    fn stop_clean(&mut self, task: &str, n: u64) {
        let cancelled = self.w.cancelled(task, n);
        let (code, cause) = if cancelled {
            (None, "cancelled")
        } else {
            (Some(0), "completed")
        };
        if self.old_order {
            self.w.stop(task, n);
            self.exited(task, n, code, cause);
        } else {
            self.exited(task, n, code, cause);
            self.w.stop(task, n);
        }
    }

    /// The end of a branch's first worker with its outcome, in the supervisor's A′ order: the worker's
    /// `provider.error`, `worker.exited`, `managed.stopped` last (the stop receipt is the commit marker). The model
    /// writes no `cost.call` (it sits between the error and `worker.exited` in the product and no model rule reads
    /// it). A supervisor that dies after `k` of the three records writes nothing more and never stops later. With
    /// `old_order` the records come as stop receipt, error, `worker.exited` (the pre-A′ order, mutation check only).
    fn end(&mut self, task: &str, o: Outcome) {
        if self.w.cancelled(task, 1) || o == Outcome::Ok {
            self.stop_clean(task, 1);
            return;
        }
        let (truth, written, dies) = o.end_shape();
        self.truth.insert((task.to_string(), 1), truth);
        // A crashed supervisor's worker reported the error yet exited 0 (what a stop receipt alone shows).
        let code: i64 = if dies { 0 } else { 1 };
        let (_, invocation, _) = self.w.allocation(task, 1).unwrap();
        let category = if truth == Outcome::Err {
            "overloaded"
        } else {
            "context_limit"
        };
        #[derive(Clone, Copy)]
        enum Rec {
            Error,
            Exited,
            Stop,
        }
        let order = if self.old_order {
            [Rec::Stop, Rec::Error, Rec::Exited]
        } else {
            [Rec::Error, Rec::Exited, Rec::Stop]
        };
        for rec in order.into_iter().take(written) {
            match rec {
                Rec::Error => self.w.push(
                    "provider.error",
                    json!({"call_id": format!("call-{task}-1"), "kind": "worker", "category": category,
                           "retry_after_s": null, "request_id": null, "observed_from": "result",
                           "observed_at": "2026-11-14T00:00:00Z"}),
                    Some(task),
                    Some(1),
                ),
                // The product's `worker_exit_cause` (af-cli `managed.rs`): exit 0 is "completed", else "unknown"
                // (never "cancelled": `interrupted` is false in these variants). The model's variants never have
                // `timed_out` (it is false in every `managed.stopped` here), so exit 0 -> "completed" matches the product.
                Rec::Exited => self.exited(task, 1, Some(code), if code == 0 { "completed" } else { "unknown" }),
                Rec::Stop => self.w.push(
                    "managed.stopped",
                    json!({"generation": 1, "invocation": invocation, "attempt": 1, "quiescent": true,
                           "exit_code": code, "signal": null, "interrupted": false, "timed_out": false,
                           "escaped": false, "output_truncated": false, "spawn_errno": null}),
                    Some(task),
                    Some(1),
                ),
            }
        }
        if dies {
            self.dead.insert((task.to_string(), 1));
        }
    }

    /// Whether a stopped generation can be collected now (the base rule; a collector that needs `worker.exited`
    /// also waits for it).
    fn collectible(&self, task: &str, n: u64) -> bool {
        self.w.collectible(task, n)
            && (!self.needs_exited
                || self
                    .w
                    .of(task, n, |p| matches!(p, Payload::WorkerExited(_))))
    }

    /// The collection rule of `collect_branch` (af-cli `managed.rs`), from the ledger alone: cancelled → unknown,
    /// replaced → nothing, a worker's `provider.error` (a consuming category → `task.failed{category}`, any other
    /// → `task.unknown{provider_error}`), a non-zero exit → `task.failed{crash}`, else published.
    fn collect(&mut self, task: &str, n: u64) {
        let (alloc, invocation, base) = self.w.allocation(task, n).unwrap();
        if self.w.cancelled(task, n) {
            self.w.push(
                "task.unknown",
                json!({"reason": "cancelled"}),
                Some(task),
                Some(n),
            );
            return;
        }
        if self.w.kept(task, alloc) != Some(true) {
            return;
        }
        let errors: Vec<crate::taxonomy::ProviderCategory> = rows_of(self.w.rows(), task, n)
            .filter_map(|r| match &r.payload {
                Payload::ProviderError(p)
                    if p.kind == ProviderKind::Worker && p.provider_reported() =>
                {
                    Some(p.category)
                }
                _ => None,
            })
            .collect();
        let exit = rows_of(self.w.rows(), task, n).find_map(|r| match &r.payload {
            Payload::ManagedStopped(s) => Some(s.exit_code),
            _ => None,
        });
        let name = |c: crate::taxonomy::ProviderCategory| {
            serde_json::to_value(c)
                .unwrap()
                .as_str()
                .unwrap()
                .to_string()
        };
        if let Some(c) = errors.iter().find(|c| c.consumes_attempt()) {
            self.w.push(
                "task.failed",
                json!({"cause": name(*c)}),
                Some(task),
                Some(n),
            );
        } else if !errors.is_empty() {
            self.w.push(
                "task.unknown",
                json!({"reason": "provider_error"}),
                Some(task),
                Some(n),
            );
        } else if exit != Some(Some(0)) {
            self.w.push(
                "task.failed",
                json!({"cause": "crash"}),
                Some(task),
                Some(n),
            );
        } else {
            let candidate = format!("c-{task}-{n}");
            let rev = self.w.content[&base];
            self.w.content.insert(candidate.clone(), rev);
            self.w.push(
                "task.published",
                json!({"generation": n, "invocation": invocation, "attempt": n, "candidate": candidate,
                       "tree_hash": format!("T{candidate}"), "base_oid": base,
                       "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"),
                       "changed_paths": ["src/x"], "changed_paths_digest": "d",
                       "changed_paths_truncated": false}),
                Some(task),
                Some(n),
            );
        }
    }

    /// The controller's collection of every collectible stopped generation.
    fn collect_ready(&mut self) {
        for task in TASKS {
            for n in 1..=8u64 {
                if self.w.allocation(task, n).is_some() && self.collectible(task, n) {
                    self.collect(task, n);
                }
            }
        }
    }

    // --- the controller: `World::drive` with collection and the user's workspace ----------------------

    fn drive(&mut self) {
        for _ in 0..400 {
            self.w.cancel_replaced();
            if !self.scenario.collects_by_event() {
                self.collect_ready();
            }
            let step = self.w.state.next_step();
            match step.effect.clone() {
                Effect::Edge {
                    edge, evidenced, ..
                } => {
                    if let Some((sha, attempt)) = evidenced {
                        self.w.push(
                            "task.evidenced",
                            json!({"sha": sha}),
                            edge.task.as_deref(),
                            Some(attempt),
                        );
                    }
                    if edge.key == "joined" {
                        self.w.push("fan_out.joined", json!({}), None, None);
                    }
                    self.w.push(
                        "edge.taken",
                        edge_payload(&edge, "x"),
                        edge.task.as_deref(),
                        None,
                    );
                    continue;
                }
                Effect::Enter {
                    task,
                    invocation,
                    path,
                    kind,
                    cause,
                    inputs,
                } => {
                    self.w.push(
                        "node.entered",
                        json!({"invocation": invocation, "path": path, "kind": kind, "scope": "task",
                               "task": task, "cause": cause, "inputs": inputs}),
                        Some(&task),
                        None,
                    );
                    continue;
                }
                Effect::Reserve {
                    task,
                    attempt,
                    cause,
                    ..
                } => {
                    if task != "_run" && !self.w.running(&task).is_empty() {
                        self.fail(&format!(
                            "INV-4: {task} attempt {attempt} reserved while {:?} runs",
                            self.w.running(&task)
                        ));
                    }
                    self.w.push(
                        "attempt.reserved",
                        json!({"task": task, "attempt": attempt,
                               "nonce": format!("n-{task}-{attempt}"), "cause": cause}),
                        Some(&task),
                        Some(attempt),
                    );
                    continue;
                }
                Effect::Baseline {
                    rev,
                    from,
                    artifact_path,
                    artifact_digest,
                    items,
                } => {
                    self.w.push(
                        "spec.baselined",
                        json!({"rev": rev, "cause": "revision", "from": from,
                               "artifact_path": artifact_path, "artifact_digest": artifact_digest,
                               "items": items}),
                        None,
                        None,
                    );
                    continue;
                }
                Effect::Done { sha, .. } => {
                    self.w.push("run.done", json!({"sha": sha}), None, None);
                    return;
                }
                Effect::Render { .. } if self.w.active_path() == "plan" => {
                    self.w.submit_plan();
                    continue;
                }
                _ => {}
            }
            match step.decision {
                Decision::Spawn => {
                    let waiting = self.w.state.spawnable();
                    if waiting.is_empty() {
                        return;
                    }
                    for task in waiting {
                        if !self.w.running(&task).is_empty() {
                            self.fail(&format!(
                                "INV-4: launch of {task} while {:?} runs",
                                self.w.running(&task)
                            ));
                        }
                        self.launch(&task);
                    }
                }
                Decision::Verify { .. } => {
                    if let Some((task, attempt, sha, stacks)) = self.w.state.task_verify_job() {
                        for stack in stacks {
                            self.w.push(
                                "evidence.verify",
                                json!({"sha": sha, "tree_hash": format!("T{sha}"), "result": "green",
                                       "stack_id": stack, "flaky": false}),
                                Some(&task),
                                Some(attempt),
                            );
                        }
                    } else if let Some((sha, stacks)) = self.w.state.verify_job() {
                        for stack in stacks {
                            self.w.push(
                                "evidence.verify",
                                json!({"sha": sha, "tree_hash": format!("T{sha}"), "result": "green",
                                       "stack_id": stack, "flaky": false}),
                                None,
                                None,
                            );
                        }
                        let (rev, items) = spec_latest(self.w.rows()).unwrap();
                        for i in items {
                            self.w.push(
                                "evidence.spec",
                                json!({"spec_id": i.spec_id, "spec_rev": rev, "sha": sha,
                                       "verifier": i.verifier, "met": true}),
                                None,
                                None,
                            );
                        }
                        self.w.push(
                            "evidence.integrity",
                            json!({"sha": sha, "tree_hash": format!("T{sha}"), "ok": true, "flags": {}}),
                            None,
                            None,
                        );
                    } else {
                        return;
                    }
                }
                Decision::Review => {
                    let sha = self.w.observed();
                    for reviewer in ["claude", "codex"] {
                        self.w.push(
                            "evidence.review",
                            json!({"sha": sha, "tree_hash": format!("T{sha}"), "verdict": "approve",
                                   "reviewer": reviewer, "angle": null,
                                   "provenance": {"provider_path": "p", "provider_version": "v",
                                                  "provider_digest": "d", "template_digest": "d",
                                                  "render_format": "r"}}),
                            None,
                            None,
                        );
                    }
                }
                Decision::Merge => {
                    // The user's workspace move is theirs to undo (`IntRestore`): never settle it silently.
                    if self.drifted {
                        return;
                    }
                    let at = self.w.active_path();
                    if self.w.observed() != self.w.head() {
                        self.w.settle();
                    } else if at == "integrate" {
                        if self
                            .w
                            .state
                            .integrate_job()
                            .is_some_and(|j| j.next.is_some())
                        {
                            self.w.int_record();
                        } else {
                            self.w.settle();
                        }
                    } else if at == "spec" {
                        self.w.spec_record();
                    } else {
                        return;
                    }
                }
                _ => return,
            }
        }
        self.fail("no fixed point");
    }

    /// `World::launch` with the model's own end and collection of a later attempt: the worker runs to its end at
    /// once (stop receipt, `worker.exited`), then the controller's collection rule applies.
    fn launch(&mut self, task: &str) {
        let Some((invocation, n)) = self.w.state.instance_spawn(task) else {
            self.fail(&format!("spawn of {task} without a waiting instance"));
        };
        let base = self.w.observed();
        self.w.push(
            "managed.allocated",
            json!({"generation": n, "invocation": invocation, "attempt": n, "path": format!("/g/{task}-{n}"),
                   "base_oid": base, "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"),
                   "expected_integration": base, "manifest_digest": "m"}),
            Some(task),
            Some(n),
        );
        self.w.push(
            "worker.started",
            json!({"kind": "spawned", "pid": null, "start_time": null, "pgid": null}),
            Some(task),
            Some(n),
        );
        if n > 1 {
            self.stop_clean(task, n);
            if self.collectible(task, n) {
                self.collect(task, n);
            }
        }
    }

    // --- the events -----------------------------------------------------------------------------------

    fn enabled(&self) -> Vec<Xe> {
        self.scenario
            .events()
            .into_iter()
            .filter(|e| !self.used.contains(&e.slot()) && self.can(*e))
            .collect()
    }

    fn can(&self, e: Xe) -> bool {
        if self.w.done() {
            return false;
        }
        let pending = crate::specdelta::pending(self.w.rows()).is_some();
        let task = |n: u8| if n == 1 { "t1" } else { "t2" };
        match e {
            Xe::Edit | Xe::LeaderEdit => true,
            Xe::Confirm => pending && !self.used.contains(&Slot::Edit2),
            Xe::Edit2 => self.used.contains(&Slot::Confirm),
            Xe::Confirm2 => pending && self.used.contains(&Slot::Edit2),
            Xe::End1(o) | Xe::End2(o) => {
                let t = task(if matches!(e, Xe::End1(_)) { 1 } else { 2 });
                self.w.allocation(t, 1).is_some()
                    && !self.w.stopped(t, 1)
                    && (o == Outcome::Ok || !self.w.cancelled(t, 1))
            }
            Xe::Pub1 | Xe::Pub2 => self.collectible(task(if e == Xe::Pub1 { 1 } else { 2 }), 1),
            Xe::LeaderAck => self.w.state.decide() == Decision::Blocked(Blocked::LeaderStatusDrift),
            Xe::IntDrift => {
                !self.drifted
                    && self.w.active_path() == "fan_out"
                    && self.w.observed() == self.w.head()
            }
            Xe::IntRestore => self.drifted,
        }
    }

    fn observe_delta(&mut self, artifact: &str, digest: &str, delta: Value) {
        let n = self.w.observations();
        self.w.push(
            "spec.observed",
            json!({"observation_seq": n + 1, "artifact_digest": artifact, "delta_digest": digest,
                   "items": [delta], "secret_shaped": false}),
            None,
            None,
        );
    }

    fn confirm(&mut self, rev: u64, artifact: &str, digest: &str, delta: Value) {
        self.w.push(
            "spec.delta_confirmed",
            json!({"rev": rev, "supersedes_rev": rev - 1, "items": [delta], "delta_digest": digest,
                   "artifact_digest": artifact,
                   "authorized_by": {"kind": "human", "channel": "chat"},
                   "recorded_by": {"kind": "agent"}}),
            None,
            None,
        );
        // The next `continue` observes the confirmed artifact: no delta against it.
        let n = self.w.observations();
        self.w.push(
            "spec.observed",
            json!({"observation_seq": n + 1, "artifact_digest": artifact, "delta_digest": null,
                   "items": [], "secret_shaped": false}),
            None,
            None,
        );
    }

    fn delta2() -> Value {
        json!({"kind": "modified", "spec_id": "S2", "requirement_before": S2, "requirement_after": S2_NEW,
               "verifier": {"kind": "test", "target": "test_s2"}})
    }

    fn act(&mut self, e: Xe) {
        self.used.insert(e.slot());
        self.path.push(e);
        match e {
            Xe::Edit => {
                let d = self.w.delta();
                self.observe_delta("A2", "D2", d);
            }
            Xe::Confirm => {
                let d = self.w.delta();
                self.confirm(2, "A2", "D2", d);
            }
            Xe::Edit2 => self.observe_delta("A3", "D3", XWorld::delta2()),
            Xe::Confirm2 => self.confirm(3, "A3", "D3", XWorld::delta2()),
            Xe::End1(o) => self.end("t1", o),
            Xe::End2(o) => self.end("t2", o),
            Xe::Pub1 => self.collect("t1", 1),
            Xe::Pub2 => self.collect("t2", 1),
            Xe::LeaderEdit => self.leader_observed("R2"),
            Xe::LeaderAck => {
                let seq = self
                    .w
                    .rows()
                    .iter()
                    .rev()
                    .find_map(|r| match &r.payload {
                        Payload::LeaderObserved(o) if o.report_digest == "R2" => {
                            Some(o.observation_seq)
                        }
                        _ => None,
                    })
                    .unwrap();
                self.w.push(
                    "approval.leader_drift_ack",
                    json!({"authorized_by": {"kind": "human", "channel": "chat"},
                           "recorded_by": {"kind": "agent"}, "observation_seq": seq,
                           "report_digest": "R2"}),
                    None,
                    None,
                );
            }
            Xe::IntDrift => {
                self.w.tree("u1");
                self.drifted = true;
            }
            Xe::IntRestore => {
                self.w.settle();
                self.drifted = false;
            }
        }
        self.drive();
    }

    /// The events outside the enumeration that always come for a live run: a running worker stops (its outcome is
    /// ok unless it ended already), a stopped generation is collected.
    fn implicit(&self) -> Vec<(String, u64, bool)> {
        let mut out = Vec::new();
        for task in TASKS {
            for n in 1..=8u64 {
                if self.w.allocation(task, n).is_none() {
                    continue;
                }
                if !self.w.stopped(task, n) {
                    // A dead supervisor's generation never gets a stop receipt.
                    if self.dead.contains(&(task.to_string(), n)) {
                        continue;
                    }
                    out.push((task.to_string(), n, false));
                } else if self.collectible(task, n) {
                    out.push((task.to_string(), n, true));
                }
            }
        }
        out
    }

    fn apply_implicit(&mut self, (task, n, collect): &(String, u64, bool)) {
        if *collect {
            self.collect(task, *n);
        } else {
            self.stop_clean(task, *n);
        }
        self.drive();
    }

    // --- the invariants -----------------------------------------------------------------------------------

    /// The invariants of the base walk (INV-4, a cancelled attempt never adopted, the done rev, the launch bound,
    /// no closed generation read as managed Unknown) and P2; the recovery class of the Decision.
    fn check_base(&self) -> Option<recovery::Class> {
        let rows = self.w.rows();
        for task in TASKS {
            if running_in(rows, task) > 1 {
                self.fail(&format!(
                    "INV-4: {task} runs {:?} at once",
                    self.w.running(task)
                ));
            }
        }
        for r in rows {
            if let Payload::AttemptCancelled(c) = &r.payload
                && self.w.of(&c.task, c.attempt, |p| {
                    matches!(p, Payload::TaskPublished(_) | Payload::TaskEvidenced(_))
                })
            {
                self.fail(&format!(
                    "the cancelled {} attempt {} was adopted",
                    c.task, c.attempt
                ));
            }
            if let Payload::IntegrationMerged(_) = &r.payload
                && let (Some(task), Some(n)) = (r.task.as_deref(), r.attempt)
                && self.w.cancelled(task, n)
            {
                self.fail(&format!("the cancelled {task} attempt {n} was integrated"));
            }
        }
        for ((task, n), o) in &self.truth {
            if *o != Outcome::Ok
                && self
                    .w
                    .of(task, *n, |p| matches!(p, Payload::TaskPublished(_)))
            {
                self.fail(&format!(
                    "S10: {task}/{n}'s worker hit a provider error ({o:?}) yet its generation is task.published"
                ));
            }
        }
        if let Some((task, n)) = error_and_published(rows) {
            self.fail(&format!(
                "{task}/{n} has a provider-reported worker error and a task.published"
            ));
        }
        let decision = self.w.state.decide();
        if matches!(
            decision,
            Decision::Wait {
                on: WaitOn::NoHandler
            }
        ) {
            self.fail("S7: the Decision is wait(no_handler)");
        }
        if !self.w.state.provider_closed().is_empty()
            && (!self.w.state.spawnable().is_empty()
                || matches!(decision, Decision::Spawn | Decision::Done))
        {
            self.fail("S12: a provider-closed branch while a spawn or done is decided");
        }
        if let Some(sha) = rows.iter().find_map(|r| match &r.payload {
            Payload::RunDone(d) => Some(d.sha.clone()),
            _ => None,
        }) && self.w.last_confirm().is_some()
        {
            let (rev, _) = spec_latest(rows).unwrap();
            let held = self.w.content.get(&sha).copied().unwrap_or(0);
            if rev < 2 || held != rev {
                self.fail(&format!(
                    "run.done at {sha}: its SPEC artifact is rev {held}, the confirmed rev is {rev}"
                ));
            }
        }
        let l = &self.w.state.policy().unwrap().limits;
        let bound = (1 + u64::from(l.max_plan_revs))
            * (1 + u64::from(l.max_revisions) + u64::from(l.max_revision_acks))
            * 2
            * (1 + u64::from(l.max_attempts) + u64::from(l.review_rounds_max));
        if self.w.launches() > bound {
            self.fail(&format!(
                "{} launches past the bound {bound}",
                self.w.launches()
            ));
        }
        let launched: Vec<(String, u64)> = rows
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::ManagedAllocated(a) => r.task.clone().map(|t| (t, a.attempt)),
                _ => None,
            })
            .collect();
        if !launched.is_empty()
            && launched.iter().all(|(t, n)| self.w.resolved(t, *n))
            && recovery::managed_unknown_unproven(rows)
        {
            // A generation a provider error closed Unknown is closed too, yet its branch is abort-only on purpose
            // (`provider_closed`, §10.5): the base walk's "never managed Unknown" is about an unproven stop.
            self.fail(
                "recovery: every launched generation is closed, yet a stop reads as unproven",
            );
        }
        if let Err(why) = p2_check(&self.w.state).and_then(|()| posthoc_check(&self.w.state)) {
            self.fail(&why);
        }
        // (Every cancel the harness would push is a deferred rotation allocated before the confirmation, so P4's
        // equality already implies it is in `cancel_due`.)
        recovery::of_decision(rows, &self.w.state.decide()).map(|(class, _)| class)
    }

    /// The recovery class of a Decision of this world.
    fn class_of(&self) -> Option<recovery::Class> {
        recovery::of_decision(self.w.rows(), &self.w.state.decide()).map(|(class, _)| class)
    }

    /// How many launched generations are closed (published, failed or unknown).
    fn resolved_count(&self) -> usize {
        TASKS
            .iter()
            .flat_map(|t| (1..=8u64).map(move |n| (*t, n)))
            .filter(|(t, n)| self.w.allocation(t, *n).is_some() && self.w.resolved(t, *n))
            .count()
    }

    /// What a collection that leaves the Decision unchanged still did: `ResumeClosed` → abort-only (the display
    /// inaccuracy), or closed one more generation while another still blocks the run (progress the Decision
    /// cannot show). Both are counted separately, never as a Decision move.
    fn collection_effect(&self, next: &XWorld, class: Option<recovery::Class>) -> (bool, bool) {
        (
            class == Some(recovery::Class::ResumeClosed)
                && next.class_of() == Some(recovery::Class::AbortOnly),
            next.resolved_count() > self.resolved_count(),
        )
    }

    /// INV-9 through the implicit events: `(the Decision moves, a collection turns resume_closed into abort-only,
    /// a collection closes a generation)`.
    fn implicit_moves(
        &self,
        decision: &Decision,
        class: Option<recovery::Class>,
    ) -> (bool, bool, bool) {
        let (mut moved, mut to_abort, mut progress) = (false, false, false);
        for x in self.implicit() {
            let mut next = self.clone();
            next.apply_implicit(&x);
            if next.w.state.decide() != *decision {
                moved = true;
            } else if x.2 {
                let (a, p) = self.collection_effect(&next, class);
                to_abort |= a;
                progress |= p;
            }
        }
        (moved, to_abort, progress)
    }

    /// The base invariants plus INV-9 through the implicit events only (no enumerated event is left).
    fn check_full(&self) -> Option<recovery::Class> {
        let class = self.check_base();
        if class == Some(recovery::Class::ResumeClosed) {
            let (moved, to_abort, progress) = self.implicit_moves(&self.w.state.decide(), class);
            if !(moved || ((to_abort || progress) && !STRICT_INV9)) {
                self.fail("INV-9: a resume_closed state no event moves");
            }
        }
        class
    }

    /// No event left: the workers end, the run is carried to its end — `run.done`, or abort-only
    /// `unknown_unresolved`.
    fn complete(&mut self) {
        self.used
            .extend(self.scenario.events().iter().map(|e| e.slot()));
        for _ in 0..32 {
            if self.w.done() {
                return;
            }
            self.drive();
            let pending = self.implicit();
            if pending.is_empty() {
                break;
            }
            for x in pending {
                self.apply_implicit(&x);
            }
            let _ = self.check_full();
        }
        if self.w.done() {
            return;
        }
        let d = self.w.state.decide();
        if d == Decision::Blocked(Blocked::UnknownUnresolved)
            && recovery::of_decision(self.w.rows(), &d).map(|(c, _)| c)
                == Some(recovery::Class::AbortOnly)
        {
            return;
        }
        self.fail(
            "S7: the run is neither done nor abort-only unknown_unresolved after every event",
        );
    }
}

// --- the walk ---------------------------------------------------------------------------------------------

#[derive(Default)]
struct Node {
    edges: Vec<(Xe, usize)>,
    class: Option<recovery::Class>,
    /// A leaf: whether completing it reaches `run.done`.
    leaf_done: Option<bool>,
    /// Only edits are left: whether completing it without them reaches `run.done`.
    pseudo_done: Option<bool>,
    path: Vec<Xe>,
    /// Abort-only with every stop receipt proven: P1 judges these (a run whose workers are merely still running
    /// reads abort-only until their stop receipts, by design).
    judged: bool,
}

#[derive(Default, Debug)]
struct Report {
    states: u64,
    edges: u64,
    deduped: u64,
    leaves: u64,
    max_queue: u64,
    abort_only: u64,
    resume_closed: u64,
    /// Abort-only states a new edit can still carry to `run.done` (not a failure: §10.5).
    released_by_new_edit: u64,
    resume_closed_without_done: u64,
    leaves_abort_only: u64,
    /// Count of states per Decision (`blocked:<reason>` for a block).
    decisions: BTreeMap<String, u64>,
    /// Count of ordering ends per Decision.
    ends: BTreeMap<String, u64>,
    /// `BLOCKED_REASONS` no state or end reached.
    unreached: Vec<String>,
    prefixes: u64,
    /// `resume_closed` states whose only moving events leave the Decision and change its recovery class (a
    /// collection that turns `resume_closed [continue]` into abort-only), counted when `STRICT_INV9` is off.
    inv9_resume_to_abort_by_collection: u64,
    /// Abort-only states with a generation launched without a stop receipt (`managed_unknown_unproven`): abort-only
    /// by design until that receipt arrives, not judged by P1.
    abort_only_unproven_stop: u64,
    /// How many of those reach `run.done` without a new SPEC edit (the worker's own stop receipt resolves them).
    abort_only_unproven_stop_reach_done: u64,
    inv9_example: String,
    /// `resume_closed` states whose only way out is a collection that closes a generation while another still blocks
    /// the run (the Decision stays `unknown_unresolved`).
    inv9_collection_progress: u64,
}

/// Whether INV-9 requires the Decision itself to change (`true`, the literal property) or accepts an event that
/// only changes the recovery class (`false`; see `Report::inv9_resume_to_abort_by_collection` for how many states depend on it).
const STRICT_INV9: bool = false;

fn label(d: &Decision) -> String {
    match d {
        Decision::Blocked(b) => format!("blocked:{}", recovery::reason(b)),
        other => serde_json::to_value(other).unwrap()["decision"]
            .as_str()
            .unwrap()
            .to_string(),
    }
}

/// Every record boundary of the records `new` appended to `parent` (a crash after each record).
fn check_prefixes(parent: &State, new: &[Record], at: &XWorld, report: &mut Report) {
    let mut st = parent.clone();
    for r in new {
        st.apply(r);
        report.prefixes += 1;
        let d = st.decide();
        if st.decide() != d {
            at.fail(&format!("prefix {}: decide() is not deterministic", r.kind));
        }
        if matches!(d, Decision::Blocked(_))
            && recovery::of_decision(st.records(), &d) != recovery::of_decision(st.records(), &d)
        {
            at.fail(&format!(
                "prefix {}: of_decision is not deterministic",
                r.kind
            ));
        }
        // S1(b): a fresh fold of the whole prefix decides the same, at every prefix.
        if fold(st.records()).decide() != d {
            at.fail(&format!(
                "prefix {}: the incremental Decision {d:?} differs from a fresh fold",
                r.kind
            ));
        }
        if let Err(why) = p2_check(&st).and_then(|()| posthoc_check(&st)) {
            at.fail(&format!(
                "prefix {} (seq {}, {} records): {why}",
                r.kind,
                r.seq,
                st.records().len()
            ));
        }
        for task in TASKS {
            if running_in(st.records(), task) > 1 {
                at.fail(&format!("prefix {}: INV-4: {task} runs twice", r.kind));
            }
        }
        if !st.provider_closed().is_empty()
            && (!st.spawnable().is_empty() || matches!(d, Decision::Spawn | Decision::Done))
        {
            at.fail(&format!(
                "prefix {}: S12: a provider-closed branch while a spawn or done is decided",
                r.kind
            ));
        }
        if let Some((task, n)) = error_and_published(st.records()) {
            at.fail(&format!(
                "prefix {}: {task}/{n} has a worker provider.error and a task.published",
                r.kind
            ));
        }
    }
}

fn bfs(scenario: Scenario, prefixes: bool, needs_exited: bool) -> Report {
    bfs_with(scenario, prefixes, needs_exited, false)
}

fn bfs_with(scenario: Scenario, prefixes: bool, needs_exited: bool, old_order: bool) -> Report {
    let start = XWorld::start(scenario, needs_exited, old_order);
    let mut report = Report::default();
    let mut visited: BTreeMap<[u8; 32], usize> = BTreeMap::new();
    let mut nodes = vec![Node::default()];
    let mut queue: VecDeque<(usize, XWorld)> = VecDeque::new();
    visited.insert(start.key(), 0);
    if prefixes {
        check_prefixes(&State::default(), start.w.rows(), &start, &mut report);
    }
    queue.push_back((0, start));
    while let Some((id, w)) = queue.pop_front() {
        report.max_queue = report.max_queue.max(queue.len() as u64 + 1);
        let class = w.check_base();
        let decision = w.w.state.decide();
        *report.decisions.entry(label(&decision)).or_default() += 1;
        nodes[id].class = class;
        nodes[id].path = w.path.clone();
        nodes[id].judged = class == Some(recovery::Class::AbortOnly)
            && !recovery::managed_unknown_unproven(w.w.rows());
        let events = w.enabled();
        let (mut moved, mut to_abort, mut progress) = (false, false, false);
        let mut edges = Vec::new();
        for e in &events {
            let mut next = w.clone();
            next.act(*e);
            if prefixes {
                let from = w.w.rows().len();
                check_prefixes(&w.w.state, &next.w.rows()[from..], &next, &mut report);
            }
            if !e.is_input() {
                if next.w.state.decide() != decision {
                    moved = true;
                } else if matches!(e, Xe::Pub1 | Xe::Pub2) {
                    let (a, p) = w.collection_effect(&next, class);
                    to_abort |= a;
                    progress |= p;
                }
            }
            let to = match visited.get(&next.key()) {
                Some(&i) => {
                    report.deduped += 1;
                    i
                }
                None => {
                    let i = nodes.len();
                    nodes.push(Node::default());
                    visited.insert(next.key(), i);
                    queue.push_back((i, next));
                    i
                }
            };
            edges.push((*e, to));
        }
        report.edges += edges.len() as u64;
        nodes[id].edges = edges;
        // INV-9: a resume_closed state has an enumerated or implicit event that changes the Decision.
        if class == Some(recovery::Class::ResumeClosed) && !moved {
            let (m, a, p) = w.implicit_moves(&decision, class);
            moved |= m;
            to_abort |= a;
            progress |= p;
            if !moved {
                if !(to_abort || progress) || STRICT_INV9 {
                    w.fail("INV-9: a resume_closed state no event moves");
                }
                // A collection moves it without changing the Decision (counted, see `STRICT_INV9`).
                if to_abort {
                    report.inv9_resume_to_abort_by_collection += 1;
                } else {
                    report.inv9_collection_progress += 1;
                }
                if report.inv9_example.is_empty() {
                    report.inv9_example = format!("{:?}", w.path);
                }
            }
        }
        if events.is_empty() {
            let mut end = w.clone();
            end.complete();
            if prefixes {
                let from = w.w.rows().len();
                check_prefixes(&w.w.state, &end.w.rows()[from..], &end, &mut report);
            }
            let _ = end.check_full();
            let done = end.w.done();
            nodes[id].leaf_done = Some(done);
            report.leaves += 1;
            if !done {
                report.leaves_abort_only += 1;
            }
            *report.ends.entry(label(&end.w.state.decide())).or_default() += 1;
        } else if events.iter().all(|e| e.is_input()) {
            let mut end = w.clone();
            end.complete();
            if prefixes {
                let from = w.w.rows().len();
                check_prefixes(&w.w.state, &end.w.rows()[from..], &end, &mut report);
            }
            nodes[id].pseudo_done = Some(end.w.done());
        }
    }
    report.states = nodes.len() as u64;
    // Backward fixpoints: from the states that complete to `run.done`, over the reversed edges (`noedit` leaves out
    // the edges of a new SPEC edit).
    let reach = |skip_edits: bool| -> Vec<bool> {
        let mut preds: Vec<Vec<usize>> = vec![Vec::new(); nodes.len()];
        for (i, n) in nodes.iter().enumerate() {
            for (e, to) in &n.edges {
                if !(skip_edits && e.is_input()) {
                    preds[*to].push(i);
                }
            }
        }
        let mut reached: Vec<bool> = nodes
            .iter()
            .map(|n| n.leaf_done == Some(true) || n.pseudo_done == Some(true))
            .collect();
        let mut work: Vec<usize> = (0..nodes.len()).filter(|i| reached[*i]).collect();
        while let Some(i) = work.pop() {
            for p in &preds[i] {
                if !reached[*p] {
                    reached[*p] = true;
                    work.push(*p);
                }
            }
        }
        reached
    };
    let (noedit, any) = (reach(true), reach(false));
    for (i, n) in nodes.iter().enumerate() {
        match n.class {
            Some(recovery::Class::AbortOnly) if !n.judged => {
                report.abort_only_unproven_stop += 1;
                if noedit[i] {
                    report.abort_only_unproven_stop_reach_done += 1;
                }
            }
            Some(recovery::Class::AbortOnly) => {
                if noedit[i] {
                    let w = XWorld::replay(scenario, needs_exited, old_order, &n.path);
                    w.fail("P1: an abort-only state reaches run.done without a new SPEC edit");
                }
                report.abort_only += 1;
                if any[i] {
                    report.released_by_new_edit += 1;
                }
            }
            Some(recovery::Class::ResumeClosed) => {
                report.resume_closed += 1;
                if !noedit[i] {
                    report.resume_closed_without_done += 1;
                }
            }
            None => {}
        }
    }
    let reached: BTreeSet<&String> = report.decisions.keys().chain(report.ends.keys()).collect();
    report.unreached = crate::decision::BLOCKED_REASONS
        .iter()
        .filter(|r| !reached.contains(&format!("blocked:{r}")))
        .map(|r| r.to_string())
        .collect();
    report
}

/// `(states, edges, leaves, abort_only, resume_closed, abort_only_released_by_new_edit, resume_closed_without_done)`
type Walk = (u64, u64, u64, u64, u64, u64, u64);

fn walk(r: &Report) -> Walk {
    (
        r.states,
        r.edges,
        r.leaves,
        r.abort_only,
        r.resume_closed,
        r.released_by_new_edit,
        r.resume_closed_without_done,
    )
}

/// Scenario A (provider × revision): the branches end ok / with a provider error that closes the generation Unknown
/// / (t1 only) with a context limit that fails it, are collected by an event, and a SPEC revision interleaves.
#[test]
fn scenario_a_provider_errors_and_a_revision() {
    let r = bfs(Scenario::A, false, false);
    assert_eq!(walk(&r), PIN_A, "{r:#?}");
    assert_eq!(
        (
            r.inv9_resume_to_abort_by_collection,
            r.inv9_collection_progress,
            r.abort_only_unproven_stop,
            r.abort_only_unproven_stop_reach_done
        ),
        (91, 4, 62, 38),
        "{r:#?}"
    );
}

/// Scenario B (leader drift): a leader status edit blocks the run (`leader_status_drift`) until `continue
/// --approve` re-baselines it, while workers end (one with a provider error) and a revision is confirmed.
#[test]
fn scenario_b_leader_drift_and_approve() {
    let r = bfs(Scenario::B, false, false);
    assert_eq!(walk(&r), PIN_B, "{r:#?}");
    assert_eq!(
        (
            r.inv9_resume_to_abort_by_collection,
            r.inv9_collection_progress,
            r.abort_only_unproven_stop,
            r.abort_only_unproven_stop_reach_done
        ),
        (0, 0, 111, 107),
        "{r:#?}"
    );
}

/// Scenario C (int moved): the user moves the integration workspace off the recorded head during the fan-out
/// (`int_moved`), the controller never restores it, and only the user's git restore clears the block.
#[test]
fn scenario_c_int_moved_and_restore() {
    let r = bfs(Scenario::C, false, false);
    assert_eq!(walk(&r), PIN_C, "{r:#?}");
    assert_eq!(
        (
            r.inv9_resume_to_abort_by_collection,
            r.inv9_collection_progress,
            r.abort_only_unproven_stop,
            r.abort_only_unproven_stop_reach_done
        ),
        (0, 0, 111, 107),
        "{r:#?}"
    );
}

/// Scenario D (two revisions in one fan-out): a second confirmed SPEC delta (rev 3, on S2) after the first.
#[test]
fn scenario_d_two_revisions_in_one_fan_out() {
    let r = bfs(Scenario::D, false, false);
    assert_eq!(walk(&r), PIN_D, "{r:#?}");
    assert_eq!(
        (
            r.inv9_resume_to_abort_by_collection,
            r.inv9_collection_progress,
            r.abort_only_unproven_stop,
            r.abort_only_unproven_stop_reach_done
        ),
        (0, 0, 26, 25),
        "{r:#?}"
    );
}

/// Scenario E under A′ (`HARNESS-PREREG.md` §7): the supervisor dies after writing 0, 1, 2 or 3 of its end records
/// `[provider.error, worker.exited, managed.stopped]`, for a non-consuming and a consuming provider error. Every
/// crash point passes S10, INV-9, S7 and the rest: before the stop receipt the generation is unproven (abort-only
/// `unknown_unresolved`), after it the collector sees the error and closes it Unknown/failed, never published.
#[test]
fn scenario_e_every_supervisor_crash_point_is_safe() {
    let r = bfs(Scenario::E, false, false);
    assert_eq!(walk(&r), PIN_E, "{r:#?}");
}

/// With A′ a stop receipt implies `worker.exited`, so the collector that also requires `worker.exited` coincides
/// with the base collector: the same space, the same counts.
#[test]
fn scenario_e_collect_requires_worker_exited() {
    let r = bfs(Scenario::E, false, true);
    assert_eq!(walk(&r), PIN_E, "{r:#?}");
}

/// Mutation check: the pre-A′ order (stop receipt first) fails S10 when the supervisor dies right after the stop
/// receipt — the receipt alone says exit 0, so the generation is collected as published.
#[test]
#[should_panic(
    expected = "yet its generation is task.published [scenario E, ordering: [End1(CrashErr(1))]]"
)]
fn scenario_e_old_order_is_caught() {
    let _ = bfs_with(Scenario::E, false, false, true);
}

/// The rest of scenario E's space (no supervisor crash) passes every property, with the base collection rule.
#[test]
fn scenario_e_without_the_crash_passes() {
    let r = bfs(Scenario::EClean, false, false);
    assert_eq!(walk(&r), PIN_E_CLEAN, "{r:#?}");
}

/// The same space with the candidate collector (`worker.exited` required) also passes: the fix does not disturb
/// the clean paths.
#[test]
fn scenario_e_without_the_crash_passes_with_worker_exited_required() {
    let r = bfs(Scenario::EClean, false, true);
    assert_eq!(walk(&r), PIN_E_CLEAN, "{r:#?}");
}

/// Scenario E with every record boundary cut, including a prefix with `provider.error` and `worker.exited` but no
/// stop receipt (A′ order) and every crash point.
#[test]
fn scenario_e_prefixes() {
    let r = bfs_with(Scenario::E, true, false, false);
    assert_eq!((walk(&r), r.prefixes), (PIN_E, PIN_E_PREFIXES), "{r:#?}");
}

#[test]
fn scenario_a_prefixes() {
    let r = bfs(Scenario::A, true, false);
    assert_eq!((walk(&r), r.prefixes), (PIN_A, PIN_A_PREFIXES), "{r:#?}");
}

#[test]
fn scenario_b_prefixes() {
    let r = bfs(Scenario::B, true, false);
    assert_eq!((walk(&r), r.prefixes), (PIN_B, PIN_B_PREFIXES), "{r:#?}");
}

#[test]
fn scenario_c_prefixes() {
    let r = bfs(Scenario::C, true, false);
    assert_eq!((walk(&r), r.prefixes), (PIN_C, PIN_C_PREFIXES), "{r:#?}");
}

#[test]
fn scenario_d_prefixes() {
    let r = bfs(Scenario::D, true, false);
    assert_eq!((walk(&r), r.prefixes), (PIN_D, PIN_D_PREFIXES), "{r:#?}");
}

const PIN_A: Walk = (1082, 1081, 426, 255, 181, 9, 91);
const PIN_B: Walk = (791, 790, 302, 14, 204, 14, 8);
const PIN_C: Walk = (791, 790, 302, 14, 204, 14, 8);
const PIN_D: Walk = (108, 107, 42, 2, 0, 2, 0);
const PIN_A_PREFIXES: u64 = 11494;
const PIN_B_PREFIXES: u64 = 12707;
const PIN_C_PREFIXES: u64 = 12631;
const PIN_D_PREFIXES: u64 = 1898;
const PIN_E: Walk = (192, 199, 74, 4, 0, 4, 0);
const PIN_E_PREFIXES: u64 = 2236;
const PIN_E_CLEAN: Walk = (52, 51, 20, 2, 0, 2, 0);

#[test]
fn only_a_quiescent_stop_ends_a_running_generation() {
    let row = |seq: u64, kind: &str, payload: Value| Record {
        seq,
        ts: "t".into(),
        kind: kind.into(),
        task: Some("t1".into()),
        attempt: Some(1),
        actor: controller(),
        payload: parse_payload(kind, payload).expect("payload"),
        hash: String::new(),
    };
    let stop = |seq: u64, quiescent: bool| {
        row(
            seq,
            "managed.stopped",
            json!({"generation": 1, "invocation": "i", "attempt": 1, "quiescent": quiescent,
                   "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
        )
    };
    let alloc = row(
        1,
        "managed.allocated",
        json!({"generation": 1, "invocation": "i", "attempt": 1, "path": "p", "base_oid": "b",
               "task_ref": "r", "expected_integration": "e", "manifest_digest": "m"}),
    );
    assert_eq!(running_in(core::slice::from_ref(&alloc), "t1"), 1);
    assert_eq!(running_in(&[alloc.clone(), stop(2, false)], "t1"), 1);
    assert_eq!(running_in(&[alloc, stop(2, false), stop(3, true)], "t1"), 0);
}
