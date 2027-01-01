//! Every interleaving of a confirmed SPEC revision during a `parallel@1` fan-out of two tasks (proposal
//! parallel-fanout §10.3 "전수 열거 시험": `next()` called directly, no model, no process).
//!
//! The run starts with both branches launched and running (A1). Ten events then happen, each at most once, in
//! every order the run allows — a depth-first walk over the enabled events of each state:
//!
//! - `Edit` — the host session edits the SPEC artifact and `continue` observes it (`spec.observed`);
//! - `Confirm` — `af spec confirm` (`spec.delta_confirmed{rev 2}`, then the observation of the confirmed artifact);
//! - `Stop1`, `Stop2` — branch t1's / t2's first worker stops (the original supervisor's quiescent stop receipt;
//!   interrupted when the controller cancelled it — the end of its process group);
//! - `Pub1`, `Pub2` — the collection of that stopped generation, by the controller's rule: published when it is still
//!   its task's current work, `task.unknown{cancelled}` when it was cancelled, nothing when a revision replaced it,
//!   not yet while a confirmed SPEC rev has no plan;
//! - `IntRecord`, `IntMove` — the controller's first integration step: `integration.merged` recorded, then the
//!   integration ref moved and the workspace observed at it;
//! - `SpecRecord`, `SpecMove` — the controller's SPEC commit: recorded (`integration.merged` without a task), then
//!   the ref moved and the workspace observed at it.
//!
//! Between events, everything else is the controller and the host session as `continue` carries them out: edges,
//! instance entries, reservations, launches (a new attempt's worker runs to its end at once), task and run verify
//! (green), reviews (approve), the plan the run asks for (t1 ← S1, t2 ← S2; a task's definition is its criterion's
//! text), the cancel of a running generation a SPEC revision replaced, and — once their events are used — later
//! integration and SPEC commit steps. When no event is left, the run is completed the same way.
//!
//! Crash injection: every new commit point is split into its record and its effect — the SPEC commit
//! (`SpecRecord` | `SpecMove`), the integration step (`IntRecord` | `IntMove`) and the cancel (the controller's
//! `attempt.cancelled` | the stop of that process group, `Stop1`/`Stop2`) — so every ordering that puts other events
//! between the two halves is a controller that died after the record and resumed later. (The checkout after a ref
//! move is not a separate state for `next()`: the workspace observation names the same `(sha, clean)` before and
//! after it.)
//!
//! Checked after every step:
//! 1. INV-4 — at most one running generation per task, and no reservation or launch of a task's attempt while an
//!    earlier generation of it runs;
//! 2. a cancelled attempt's output is never adopted (no `task.published`, `task.evidenced` or `integration.merged`
//!    of it);
//! 3. after a confirmation, `run.done` names a tree whose SPEC artifact is the latest confirmed rev (≥ 2);
//! 4. INV-9 — a `resume_closed` blocked state has an event that changes the Decision;
//! 5. the worker launches stay within (1 + max_plan_revs) × (1 + max_revisions + max_revision_acks) × max_tasks ×
//!    (1 + max_attempts + review_rounds_max).
//!
//! And at the end of every ordering: the run is done.

use super::*;
use crate::ledger::Record;
use crate::record::parse_payload;
use crate::recovery;
use alloc::collections::{BTreeMap, BTreeSet};
use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use serde_json::{Value, json};

const TASKS: [&str; 2] = ["t1", "t2"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Ev {
    Edit,
    Confirm,
    Stop1,
    Stop2,
    Pub1,
    Pub2,
    IntRecord,
    IntMove,
    SpecRecord,
    SpecMove,
}

const EVENTS: [Ev; 10] = [
    Ev::Edit,
    Ev::Confirm,
    Ev::Stop1,
    Ev::Stop2,
    Ev::Pub1,
    Ev::Pub2,
    Ev::IntRecord,
    Ev::IntMove,
    Ev::SpecRecord,
    Ev::SpecMove,
];

fn item(id: &str, text: &str) -> Value {
    json!({"spec_id": id, "requirement": text,
           "verifier": {"kind": "test", "target": format!("test_{}", id.to_lowercase())}})
}

const S1: &str = "task one adds its file under src/a";
const S1_NEW: &str = "task one adds its file under src/a, twice";
const S2: &str = "task two adds its file under src/b";

#[derive(Clone)]
struct World {
    state: State,
    seq: u64,
    used: BTreeSet<Ev>,
    /// The SPEC rev of the artifact each integration sha holds.
    content: BTreeMap<String, u64>,
    path: Vec<Ev>,
    /// A task the next plan leaves out (a test of a plan that drops a branch).
    dropped: Option<&'static str>,
    /// A SPEC delta the host edits right after a plan is validated, so the new fan_out's starts are held.
    hold: bool,
    /// A later attempt whose stopped worker is left uncollected (a test of a ledger waiting for its collection).
    uncollected: Option<(&'static str, u64)>,
}

fn controller() -> crate::record::Actor {
    serde_json::from_value(json!({"kind": "controller"})).unwrap()
}

impl World {
    fn push(&mut self, kind: &str, payload: Value, task: Option<&str>, attempt: Option<u64>) {
        self.seq += 1;
        let payload = parse_payload(kind, payload).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let record = Record {
            seq: self.seq,
            ts: "t".into(),
            kind: kind.into(),
            task: task.map(str::to_owned),
            attempt,
            actor: controller(),
            payload,
            hash: String::new(),
        };
        self.state.apply(&record);
    }

    fn rows(&self) -> &[Record] {
        self.state.records()
    }

    fn fail(&self, why: &str) -> ! {
        let tail: Vec<String> = self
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
            "{why}\n  ordering: {:?}\n  decision: {:?}\n  ledger tail:\n    {}",
            self.path,
            self.state.decide(),
            tail.join("\n    ")
        )
    }

    fn start() -> World {
        World::start_with_revisions(3)
    }

    /// The run of `start`, with `max_revisions` pinned as given (0: the first confirmed revision is the cap).
    fn start_with_revisions(max_revisions: u32) -> World {
        let mut w = World {
            state: State::default(),
            seq: 0,
            used: BTreeSet::new(),
            content: BTreeMap::new(),
            path: Vec::new(),
            dropped: None,
            hold: false,
            uncollected: None,
        };
        w.content.insert("b0".into(), 0);
        w.content.insert("s1".into(), 1);
        let digest = graph::expand(&graph::parallel_stage1()).digest();
        w.push(
            "run.created",
            json!({"kit_version": "x", "render_format": "r", "pricing_digest": "d",
                   "prompt_protocol_digest": "d", "providers": [],
                   "host_compat": {"host": "claude", "registered": true, "roles": []},
                   "enforcement": "none", "integration_base_oid": "b0", "cost": {"coverage": "c"},
                   "security_digest": "S", "managed_worker": true}),
            None,
            None,
        );
        w.push(
            "policy.pinned",
            json!({"max_attempts": 2, "max_plan_revs": 2, "review_rounds_max": 2, "max_plan_submissions": 5,
                   "max_revisions": max_revisions, "max_revision_acks": 2, "max_node_invocations": null,
                   "provider_retry": {"max": 3, "backoff_s": [1]}, "verify": {"rerun_on_fail": 0},
                   "changed_paths_max": 10, "max_parallel": 2}),
            None,
            None,
        );
        w.push(
            "bundle.pinned",
            json!({"graph": {"id": "parallel", "version": 1, "digest_source": "d", "digest_expanded": digest,
                             "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
                             "loader_format": "1", "source": null, "eval_status": "candidate",
                             "selected_by": "explicit"},
                   "team": null, "skills": {}, "skills_placements": {},
                   "profile": {"stacks": [{"id": "default", "profile": "p", "digest": "d", "root": ".",
                                           "provision_root": ".", "depends_on": [], "gates_always": false,
                                           "selected_by": "explicit", "overrides_team": false,
                                           "ignored_overrides": [], "signals": []}],
                               "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                               "detect_rules_digest": "d", "stacks_declaration_digest": "d",
                               "effective_digest": "d"}}),
            None,
            None,
        );
        w.push(
            "ws.allocated",
            json!({"ws": "int-1", "kind": "integration", "path": "/int", "branch": "refs/heads/int-1",
                   "base_oid": "b0", "host_registrations": null}),
            None,
            None,
        );
        w.push(
            "spec.baselined",
            json!({"rev": 1, "cause": "initial", "artifact_path": ".agent-flow/spec.md",
                   "artifact_digest": "A1", "items": [item("S1", S1), item("S2", S2)]}),
            None,
            None,
        );
        w.push(
            "node.entered",
            json!({"invocation": "i1", "path": "spec", "kind": "spec", "scope": "run", "cause": "start",
                   "inputs": {}}),
            None,
            None,
        );
        w.push(
            "attempt.reserved",
            json!({"task": "_run", "attempt": 1, "nonce": "n-run", "cause": "initial"}),
            Some("_run"),
            Some(1),
        );
        w.tree("s1");
        // The plan, the fan_out, both reservations and both launches; the first workers stay running (A1).
        w.drive();
        w
    }

    fn tree(&mut self, sha: &str) {
        self.push(
            "evidence.tree",
            json!({"sha": sha, "clean": true, "diff": {"base_oid": "b0", "target_oid": sha},
                   "changed_paths": [".agent-flow/spec.md", "src/x"], "changed_paths_digest": "d",
                   "changed_paths_truncated": false, "tree_hash": format!("T{sha}")}),
            None,
            None,
        );
    }

    // --- reading -----------------------------------------------------------------------------------

    fn done(&self) -> bool {
        self.rows()
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)))
    }

    fn observed(&self) -> String {
        self.rows()
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::EvidenceTree(t) => Some(t.sha.clone()),
                _ => None,
            })
            .unwrap_or_else(|| "b0".into())
    }

    /// The latest `integration.merged`: `(seq, sha, task)`.
    fn last_merge(&self) -> Option<(u64, String, Option<String>)> {
        self.rows().iter().rev().find_map(|r| match &r.payload {
            Payload::IntegrationMerged(m) => Some((r.seq, m.sha.clone(), r.task.clone())),
            _ => None,
        })
    }

    /// The integration head the ledger records (the last merge, else the tree the first fan_out started from).
    fn head(&self) -> String {
        self.last_merge()
            .map(|m| m.1)
            .unwrap_or_else(|| "s1".into())
    }

    fn allocation(&self, task: &str, attempt: u64) -> Option<(u64, String, String)> {
        self.rows().iter().find_map(|r| match &r.payload {
            Payload::ManagedAllocated(a)
                if r.task.as_deref() == Some(task) && a.attempt == attempt =>
            {
                Some((r.seq, a.invocation.clone(), a.base_oid.clone()))
            }
            _ => None,
        })
    }

    fn of(&self, task: &str, attempt: u64, pred: impl Fn(&Payload) -> bool) -> bool {
        self.rows().iter().any(|r| {
            r.task.as_deref() == Some(task) && r.attempt == Some(attempt) && pred(&r.payload)
        })
    }

    fn stopped(&self, task: &str, attempt: u64) -> bool {
        self.of(task, attempt, |p| matches!(p, Payload::ManagedStopped(_)))
    }

    fn cancelled(&self, task: &str, attempt: u64) -> bool {
        self.rows().iter().any(|r| {
            matches!(&r.payload, Payload::AttemptCancelled(c) if c.task == task && c.attempt == attempt)
        })
    }

    fn resolved(&self, task: &str, attempt: u64) -> bool {
        self.of(task, attempt, |p| {
            matches!(
                p,
                Payload::TaskPublished(_) | Payload::TaskUnknown(_) | Payload::TaskFailed(_)
            )
        })
    }

    /// Launched generations of `task` without a stop receipt.
    fn running(&self, task: &str) -> Vec<u64> {
        self.rows()
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::ManagedAllocated(a) if r.task.as_deref() == Some(task) => Some(a.attempt),
                _ => None,
            })
            .filter(|n| !self.stopped(task, *n))
            .collect()
    }

    fn launches(&self) -> u64 {
        self.rows()
            .iter()
            .filter(|r| matches!(r.payload, Payload::ManagedAllocated(_)))
            .count() as u64
    }

    fn last_confirm(&self) -> Option<u64> {
        self.rows()
            .iter()
            .rev()
            .find(|r| matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
            .map(|r| r.seq)
    }

    fn active_path(&self) -> String {
        self.state
            .active()
            .map(|i| i.path.clone())
            .unwrap_or_default()
    }

    fn plans(&self) -> Vec<(u64, crate::record::PlanValidated)> {
        self.rows()
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::PlanValidated(p) => Some((r.seq, p.clone())),
                _ => None,
            })
            .collect()
    }

    /// The seq of the plan rev a task's current instance belongs to: a plan rev opened by a SPEC revision keeps an
    /// unchanged task's instance of the rev named by `unchanged_from_rev` (proposal §10.3 decision 1).
    fn task_base(&self, plan_seq: u64, task: &str) -> u64 {
        let plans = self.plans();
        let mut at = plans.iter().position(|(s, _)| *s == plan_seq).unwrap();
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
                _ => return *seq,
            }
        }
    }

    /// The controller's collection rule: whether a generation launched at `launched` is still its task's current
    /// work (`None`: a confirmed SPEC rev has no plan yet).
    fn kept(&self, task: &str, launched: u64) -> Option<bool> {
        let later = self.rows().iter().any(|r| {
            r.seq > launched
                && matches!(
                    r.payload,
                    Payload::SpecDeltaConfirmed(_) | Payload::PlanValidated(_)
                )
        });
        if !later {
            return Some(true);
        }
        let (seq, plan) = self.plans().last().cloned()?;
        let (rev, _) = spec_latest(self.rows())?;
        if plan.spec_rev != rev {
            return None;
        }
        Some(self.task_base(seq, task) < launched)
    }

    // --- the controller and the host session ---------------------------------------------------

    /// The cancel a SPEC revision asks for: a deferred rotation whose running generation was launched before the
    /// latest confirmation (proposal §10.3 decision 2).
    fn cancel_replaced(&mut self) {
        let Some(confirm) = self.last_confirm() else {
            return;
        };
        for (task, n) in self.state.deferred_rotations() {
            let Some((alloc, _, _)) = self.allocation(&task, n) else {
                continue;
            };
            if alloc < confirm && !self.cancelled(&task, n) {
                self.push(
                    "attempt.cancelled",
                    json!({"task": task, "attempt": n,
                           "authorized_by": {"kind": "human", "channel": "chat"}}),
                    Some(&task),
                    Some(n),
                );
            }
        }
    }

    fn launch(&mut self, task: &str) {
        let Some((invocation, n)) = self.state.instance_spawn(task) else {
            self.fail(&format!("spawn of {task} without a waiting instance"));
        };
        if !self.running(task).is_empty() {
            self.fail(&format!(
                "INV-4: launch of {task} attempt {n} while {:?} runs",
                self.running(task)
            ));
        }
        let base = self.observed();
        self.push(
            "managed.allocated",
            json!({"generation": n, "invocation": invocation, "attempt": n, "path": format!("/g/{task}-{n}"),
                   "base_oid": base, "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"),
                   "expected_integration": base, "manifest_digest": "m"}),
            Some(task),
            Some(n),
        );
        self.push(
            "worker.started",
            json!({"kind": "spawned", "pid": null, "start_time": null, "pgid": null}),
            Some(task),
            Some(n),
        );
        if n > 1 {
            // A later attempt's worker runs to its end at once.
            self.stop(task, n);
            if !self.uncollected.is_some_and(|(t, m)| t == task && m == n) {
                self.collect(task, n);
            }
        }
    }

    fn stop(&mut self, task: &str, n: u64) {
        let (_, invocation, _) = self.allocation(task, n).unwrap();
        let cancelled = self.cancelled(task, n);
        self.push(
            "managed.stopped",
            json!({"generation": n, "invocation": invocation, "attempt": n, "quiescent": true,
                   "exit_code": if cancelled { Value::Null } else { json!(0) },
                   "signal": if cancelled { json!(9) } else { Value::Null },
                   "interrupted": cancelled, "timed_out": false, "escaped": false,
                   "output_truncated": false, "spawn_errno": null}),
            Some(task),
            Some(n),
        );
    }

    /// Whether the collection of a stopped generation can be decided now.
    fn collectible(&self, task: &str, n: u64) -> bool {
        let Some((alloc, _, _)) = self.allocation(task, n) else {
            return false;
        };
        self.stopped(task, n)
            && !self.resolved(task, n)
            && (self.cancelled(task, n) || self.kept(task, alloc) == Some(true))
    }

    fn collect(&mut self, task: &str, n: u64) {
        let (alloc, invocation, base) = self.allocation(task, n).unwrap();
        if self.cancelled(task, n) {
            self.push(
                "task.unknown",
                json!({"reason": "cancelled"}),
                Some(task),
                Some(n),
            );
            return;
        }
        if self.kept(task, alloc) != Some(true) {
            return;
        }
        let candidate = format!("c-{task}-{n}");
        let rev = self.content[&base];
        self.content.insert(candidate.clone(), rev);
        self.push(
            "task.published",
            json!({"generation": n, "invocation": invocation, "attempt": n, "candidate": candidate,
                   "tree_hash": format!("T{candidate}"), "base_oid": base,
                   "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"), "changed_paths": ["src/x"],
                   "changed_paths_digest": "d", "changed_paths_truncated": false}),
            Some(task),
            Some(n),
        );
    }

    fn submit_plan(&mut self) {
        let (spec_rev, items) = spec_latest(self.rows()).unwrap();
        let text = |id: &str| {
            items
                .iter()
                .find(|i| i.spec_id == id)
                .map(|i| i.requirement.clone())
                .unwrap()
        };
        let previous = self.plans().last().map(|(_, p)| p.clone());
        let rev = previous.as_ref().map_or(1, |p| p.rev + 1);
        let reworked = self
            .state
            .active()
            .is_some_and(|i| i.via == Some(crate::record::EdgeClass::Rework));
        let cause = match rev {
            1 => "initial",
            _ if reworked => "rework",
            _ => "revision",
        };
        let tasks: Vec<Value> = [("t1", "S1"), ("t2", "S2")]
            .iter()
            .filter(|(task, _)| Some(*task) != self.dropped)
            .map(|(task, id)| {
                let digest = format!("{task}:{}", text(id));
                let unchanged = previous.as_ref().and_then(|p| {
                    p.tasks
                        .iter()
                        .any(|t| t.task_id == *task && t.def_digest == digest)
                        .then_some(p.rev)
                });
                json!({"task_id": task, "def_digest": digest, "unchanged_from_rev": unchanged})
            })
            .collect();
        self.push(
            "plan.validated",
            json!({"rev": rev, "cause": cause, "spec_rev": spec_rev, "tasks": tasks}),
            None,
            None,
        );
    }

    fn int_record(&mut self) {
        let job = self.state.integrate_job().unwrap();
        let (task, attempt, candidate, base) = job.next.unwrap();
        let head = self.head();
        let new = if base == head {
            candidate
        } else {
            format!("m({head},{candidate})")
        };
        let rev = self.content[&head];
        self.content.insert(new.clone(), rev);
        self.push(
            "integration.merged",
            json!({"sha": new}),
            Some(&task),
            Some(attempt),
        );
    }

    fn spec_record(&mut self) {
        let head = self.head();
        let (rev, _) = spec_latest(self.rows()).unwrap();
        let commit = format!("spec{rev}({head})");
        self.content.insert(commit.clone(), rev);
        self.push("integration.merged", json!({"sha": commit}), None, None);
    }

    /// The ref moved to the recorded head and the workspace observed there.
    fn settle(&mut self) {
        let head = self.head();
        self.tree(&head);
    }

    /// Carry out what the run asks for until it needs an event (or is settled).
    fn drive(&mut self) {
        for _ in 0..400 {
            self.cancel_replaced();
            // The host edits the SPEC again the moment the revision's fan_out is entered: a delta pending holds
            // every new start of it (proposal parallel-fanout §10.3).
            if self.hold && self.plans().len() == 2 && self.active_path() == "fan_out" {
                self.hold = false;
                let n = self.observations();
                self.push(
                    "spec.observed",
                    json!({"observation_seq": n + 1, "artifact_digest": "A3", "delta_digest": "D3",
                           "items": [self.delta()], "secret_shaped": false}),
                    None,
                    None,
                );
            }
            let step = self.state.next_step();
            match step.effect.clone() {
                Effect::Edge {
                    edge, evidenced, ..
                } => {
                    if let Some((sha, attempt)) = evidenced {
                        self.push(
                            "task.evidenced",
                            json!({"sha": sha}),
                            edge.task.as_deref(),
                            Some(attempt),
                        );
                    }
                    if edge.key == "joined" {
                        self.push("fan_out.joined", json!({}), None, None);
                    }
                    self.push(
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
                    self.push(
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
                    if task != "_run" && !self.running(&task).is_empty() {
                        self.fail(&format!(
                            "INV-4: {task} attempt {attempt} reserved while {:?} runs",
                            self.running(&task)
                        ));
                    }
                    self.push(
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
                    self.push(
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
                    self.push("run.done", json!({"sha": sha}), None, None);
                    return;
                }
                Effect::Render { .. } if self.active_path() == "plan" => {
                    self.submit_plan();
                    continue;
                }
                _ => {}
            }
            match step.decision {
                Decision::Spawn => {
                    let waiting = self.state.spawnable();
                    if waiting.is_empty() {
                        return;
                    }
                    for task in waiting {
                        self.launch(&task);
                    }
                }
                Decision::Verify { .. } => {
                    if let Some((task, attempt, sha, stacks)) = self.state.task_verify_job() {
                        for stack in stacks {
                            self.push(
                                "evidence.verify",
                                json!({"sha": sha, "tree_hash": format!("T{sha}"), "result": "green",
                                       "stack_id": stack, "flaky": false}),
                                Some(&task),
                                Some(attempt),
                            );
                        }
                    } else if let Some((sha, stacks)) = self.state.verify_job() {
                        for stack in stacks {
                            self.push(
                                "evidence.verify",
                                json!({"sha": sha, "tree_hash": format!("T{sha}"), "result": "green",
                                       "stack_id": stack, "flaky": false}),
                                None,
                                None,
                            );
                        }
                        let (rev, items) = spec_latest(self.rows()).unwrap();
                        for i in items {
                            self.push(
                                "evidence.spec",
                                json!({"spec_id": i.spec_id, "spec_rev": rev, "sha": sha,
                                       "verifier": i.verifier, "met": true}),
                                None,
                                None,
                            );
                        }
                        self.push(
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
                    let sha = self.observed();
                    for reviewer in ["claude", "codex"] {
                        self.push(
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
                    let at = self.active_path();
                    let (record, moved) = if at == "integrate" {
                        (Ev::IntRecord, Ev::IntMove)
                    } else if at == "spec" {
                        (Ev::SpecRecord, Ev::SpecMove)
                    } else {
                        return;
                    };
                    if !(self.used.contains(&record) && self.used.contains(&moved)) {
                        return;
                    }
                    if self.observed() != self.head() {
                        self.settle();
                    } else if at == "integrate" {
                        if self.state.integrate_job().is_some_and(|j| j.next.is_some()) {
                            self.int_record();
                        } else {
                            self.settle();
                        }
                    } else {
                        self.spec_record();
                    }
                }
                _ => return,
            }
        }
        self.fail("no fixed point");
    }

    // --- the events ----------------------------------------------------------------------------------

    fn enabled(&self) -> Vec<Ev> {
        EVENTS
            .iter()
            .copied()
            .filter(|e| !self.used.contains(e) && self.can(*e))
            .collect()
    }

    fn can(&self, e: Ev) -> bool {
        if self.done() {
            return false;
        }
        let merge = self.state.decide() == Decision::Merge;
        match e {
            Ev::Edit => true,
            Ev::Confirm => crate::specdelta::pending(self.rows()).is_some(),
            Ev::Stop1 | Ev::Stop2 => {
                let task = if e == Ev::Stop1 { "t1" } else { "t2" };
                self.allocation(task, 1).is_some() && !self.stopped(task, 1)
            }
            Ev::Pub1 | Ev::Pub2 => {
                let task = if e == Ev::Pub1 { "t1" } else { "t2" };
                self.collectible(task, 1)
            }
            Ev::IntRecord => {
                merge
                    && self.active_path() == "integrate"
                    && self.observed() == self.head()
                    && self.state.integrate_job().is_some_and(|j| j.next.is_some())
            }
            Ev::IntMove => self
                .last_merge()
                .is_some_and(|(_, sha, task)| task.is_some() && sha != self.observed()),
            Ev::SpecRecord => {
                merge
                    && self.active_path() == "spec"
                    && self.observed() == self.head()
                    && !self.state.active().is_some_and(|inv| {
                        self.rows().iter().any(|r| {
                            r.seq > inv.entered
                                && r.task.is_none()
                                && matches!(r.payload, Payload::IntegrationMerged(_))
                        })
                    })
            }
            Ev::SpecMove => self
                .last_merge()
                .is_some_and(|(_, sha, task)| task.is_none() && sha != self.observed()),
        }
    }

    /// One event, then everything the controller and the host session do until the next event is needed.
    fn act(&mut self, e: Ev) {
        self.used.insert(e);
        self.path.push(e);
        match e {
            Ev::Edit => {
                let n = self.observations();
                self.push(
                    "spec.observed",
                    json!({"observation_seq": n + 1, "artifact_digest": "A2", "delta_digest": "D2",
                           "items": [self.delta()], "secret_shaped": false}),
                    None,
                    None,
                );
            }
            Ev::Confirm => {
                self.push(
                    "spec.delta_confirmed",
                    json!({"rev": 2, "supersedes_rev": 1, "items": [self.delta()], "delta_digest": "D2",
                           "artifact_digest": "A2",
                           "authorized_by": {"kind": "human", "channel": "chat"},
                           "recorded_by": {"kind": "agent"}}),
                    None,
                    None,
                );
                // The next `continue` observes the confirmed artifact: no delta against rev 2.
                let n = self.observations();
                self.push(
                    "spec.observed",
                    json!({"observation_seq": n + 1, "artifact_digest": "A2", "delta_digest": null,
                           "items": [], "secret_shaped": false}),
                    None,
                    None,
                );
            }
            Ev::Stop1 => self.stop("t1", 1),
            Ev::Stop2 => self.stop("t2", 1),
            Ev::Pub1 => self.collect("t1", 1),
            Ev::Pub2 => self.collect("t2", 1),
            Ev::IntRecord => self.int_record(),
            Ev::IntMove | Ev::SpecMove => self.settle(),
            Ev::SpecRecord => self.spec_record(),
        }
        self.drive();
    }

    fn observations(&self) -> u64 {
        self.rows()
            .iter()
            .filter(|r| matches!(r.payload, Payload::SpecObserved(_)))
            .count() as u64
    }

    fn delta(&self) -> Value {
        json!({"kind": "modified", "spec_id": "S1", "requirement_before": S1, "requirement_after": S1_NEW,
               "verifier": {"kind": "test", "target": "test_s1"}})
    }

    /// The events outside the enumeration that always come for a live run: a running worker stops, a stopped
    /// generation is collected.
    fn implicit(&self) -> Vec<(String, u64, bool)> {
        let mut out = Vec::new();
        for task in TASKS {
            for n in 1..=8u64 {
                if self.allocation(task, n).is_none() {
                    continue;
                }
                if !self.stopped(task, n) {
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
            self.stop(task, *n);
        }
        self.drive();
    }

    // --- the invariants ---------------------------------------------------------------------------------

    /// The invariants of the state; `true` when it is a `resume_closed` blocked
    /// state (whose exit was found).
    fn check(&self) -> bool {
        for task in TASKS {
            if self.running(task).len() > 1 {
                self.fail(&format!(
                    "INV-4: {task} runs {:?} at once",
                    self.running(task)
                ));
            }
        }
        for r in self.rows() {
            if let Payload::AttemptCancelled(c) = &r.payload
                && self.of(&c.task, c.attempt, |p| {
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
                && self.cancelled(task, n)
            {
                self.fail(&format!("the cancelled {task} attempt {n} was integrated"));
            }
        }
        if let Some(sha) = self.rows().iter().find_map(|r| match &r.payload {
            Payload::RunDone(d) => Some(d.sha.clone()),
            _ => None,
        }) && self.last_confirm().is_some()
        {
            let (rev, _) = spec_latest(self.rows()).unwrap();
            let held = self.content.get(&sha).copied().unwrap_or(0);
            if rev < 2 || held != rev {
                self.fail(&format!(
                    "run.done at {sha}: its SPEC artifact is rev {held}, the confirmed rev is {rev}"
                ));
            }
        }
        let policy = self.state.policy().unwrap();
        let l = &policy.limits;
        let bound = (1 + u64::from(l.max_plan_revs))
            * (1 + u64::from(l.max_revisions) + u64::from(l.max_revision_acks))
            * 2
            * (1 + u64::from(l.max_attempts) + u64::from(l.review_rounds_max));
        if self.launches() > bound {
            self.fail(&format!(
                "{} launches past the bound {bound}",
                self.launches()
            ));
        }
        // INV-9 (recovery, proposal parallel-fanout §10.3 decision 2): once every launched
        // generation is closed — published, failed, or `task.unknown{cancelled}` after a
        // cancel — the run never reads as managed Unknown (abort-only).
        let launched: Vec<(String, u64)> = self
            .rows()
            .iter()
            .filter_map(|r| match &r.payload {
                Payload::ManagedAllocated(a) => r.task.clone().map(|t| (t, a.attempt)),
                _ => None,
            })
            .collect();
        if !launched.is_empty()
            && launched.iter().all(|(t, n)| self.resolved(t, *n))
            && recovery::managed_unknown(self.rows())
        {
            self.fail("recovery: every launched generation is closed, yet the run reads as managed Unknown");
        }
        let decision = self.state.decide();
        if let Some((recovery::Class::ResumeClosed, _)) =
            recovery::of_decision(self.rows(), &decision)
        {
            let moves = self.enabled().into_iter().any(|e| {
                let mut next = self.clone();
                next.act(e);
                next.state.decide() != decision
            }) || self.implicit().iter().any(|x| {
                let mut next = self.clone();
                next.apply_implicit(x);
                next.state.decide() != decision
            });
            if !moves {
                self.fail("INV-9: a resume_closed state no event moves");
            }
            return true;
        }
        false
    }

    /// No event left: the workers end, the run is carried to its end.
    fn complete(&mut self) {
        self.used.extend(EVENTS);
        for _ in 0..32 {
            if self.done() {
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
            let _ = self.check();
        }
        if !self.done() {
            self.fail("the run is not done after every event");
        }
    }
}

struct Stats {
    orderings: u64,
    states: u64,
    revised: u64,
    resume_closed: u64,
}

fn explore(w: &World, stats: &mut Stats) {
    let events = w.enabled();
    if events.is_empty() {
        let mut end = w.clone();
        end.complete();
        if end.check() {
            stats.resume_closed += 1;
        }
        stats.orderings += 1;
        if end.last_confirm().is_some() {
            stats.revised += 1;
        }
        return;
    }
    for e in events {
        let mut next = w.clone();
        next.act(e);
        if next.check() {
            stats.resume_closed += 1;
        }
        stats.states += 1;
        explore(&next, stats);
    }
}

#[test]
fn every_ordering_of_a_spec_revision_during_a_two_task_fan_out_keeps_the_invariants() {
    let start = World::start();
    assert_eq!(start.running("t1"), vec![1]);
    assert_eq!(start.running("t2"), vec![1]);
    let mut stats = Stats {
        orderings: 0,
        states: 0,
        revised: 0,
        resume_closed: 0,
    };
    let _ = start.check();
    explore(&start, &mut stats);
    // The walk is exhaustive and deterministic: its size is a property of the events' order constraints
    // (af-core has no std and prints nothing: the counts are pinned here).
    assert_eq!(
        (
            stats.orderings,
            stats.states,
            stats.revised,
            stats.resume_closed
        ),
        (160, 834, 154, 66),
        "(orderings, states, orderings with a confirmation, resume_closed states probed)"
    );
}

/// A branch worker's `provider.error` (proposal parallel-fanout §10.5): the generation it ends is closed by its
/// own record — `task.failed{cause}` for a consuming category (that branch retries), `task.unknown{provider_error}`
/// for any other (abort-only) — and the run never reads it as the run-level `provider_unavailable`, which no
/// branch event could ever clear.
mod provider_errors {
    use super::*;

    fn error(w: &mut World, task: &str, n: u64, category: &str) {
        w.push(
            "provider.error",
            json!({"call_id": format!("call-{task}-{n}"), "kind": "worker", "category": category,
                   "retry_after_s": null, "request_id": null, "observed_from": "result",
                   "observed_at": "2026-11-14T00:00:00Z"}),
            Some(task),
            Some(n),
        );
    }

    /// The original supervisor's quiescent stop of a worker that exited 1.
    fn stop_exit_1(w: &mut World, task: &str, n: u64) {
        let (_, invocation, _) = w.allocation(task, n).unwrap();
        w.push(
            "managed.stopped",
            json!({"generation": n, "invocation": invocation, "attempt": n, "quiescent": true,
                   "exit_code": 1, "signal": null, "interrupted": false, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
            Some(task),
            Some(n),
        );
    }

    /// Everything the controller does for a branch until it needs a launch's outcome: entries, reservations and
    /// the launch itself (a worker that is still running).
    fn launch_next(w: &mut World, task: &str) {
        for _ in 0..20 {
            let step = w.state.next_step();
            match step.effect {
                Effect::Enter {
                    task,
                    invocation,
                    path,
                    kind,
                    cause,
                    inputs,
                } => w.push(
                    "node.entered",
                    json!({"invocation": invocation, "path": path, "kind": kind, "scope": "task",
                           "task": task, "cause": cause, "inputs": inputs}),
                    Some(&task),
                    None,
                ),
                Effect::Reserve {
                    task,
                    attempt,
                    cause,
                    ..
                } => w.push(
                    "attempt.reserved",
                    json!({"task": task, "attempt": attempt,
                           "nonce": format!("n-{task}-{attempt}"), "cause": cause}),
                    Some(&task),
                    Some(attempt),
                ),
                _ => break,
            }
        }
        let (invocation, n) = w
            .state
            .instance_spawn(task)
            .unwrap_or_else(|| w.fail(&format!("{task} waits for no launch")));
        w.push(
            "managed.allocated",
            json!({"generation": n, "invocation": invocation, "attempt": n,
                   "path": format!("/g/{task}-{n}"), "base_oid": "s1",
                   "task_ref": format!("refs/heads/af/r/{task}-a{n}/head"),
                   "expected_integration": "s1", "manifest_digest": "m"}),
            Some(task),
            Some(n),
        );
    }

    /// `t2` ends well and is collected, so only `t1`'s fate decides the run.
    fn world_with_t2_published() -> World {
        let mut w = World::start();
        w.stop("t2", 1);
        w.collect("t2", 1);
        w.drive();
        w
    }

    fn recovery_class(w: &World) -> Option<crate::recovery::Class> {
        crate::recovery::of_decision(w.rows(), &w.state.decide()).map(|(class, _)| class)
    }

    #[test]
    fn a_non_consuming_worker_error_is_no_run_level_provider_unavailable() {
        let mut w = world_with_t2_published();
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.drive();
        assert!(
            !matches!(
                w.state.decide(),
                Decision::Blocked(Blocked::ProviderUnavailable { .. })
            ),
            "a branch's error is its own: {:?}",
            w.state.decide()
        );
    }

    #[test]
    fn a_non_consuming_worker_error_closes_its_generation_as_task_unknown_and_the_run_is_abort_only()
     {
        let mut w = world_with_t2_published();
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        w.drive();
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(
            recovery_class(&w),
            Some(crate::recovery::Class::AbortOnly),
            "no continue can launch that branch again"
        );
        // It consumed nothing: the branch got no new attempt.
        assert_eq!(w.state.next_attempt("t1"), 2);
        assert!(w.state.instance_spawn("t1").is_none());
    }

    #[test]
    fn a_branch_closed_by_a_provider_error_holds_back_every_new_launch_of_the_run() {
        // t2 failed and waits for its retry's launch; t1's generation was closed unknown: the run cannot finish,
        // so no more work is launched for it (the same hold as any other Unknown branch, §3.3).
        let mut w = World::start();
        stop_exit_1(&mut w, "t2", 1);
        w.push(
            "task.failed",
            json!({"cause": "crash"}),
            Some("t2"),
            Some(1),
        );
        error(&mut w, "t1", 1, "rate_limit");
        stop_exit_1(&mut w, "t1", 1);
        assert_eq!(
            w.state.decide(),
            Decision::Spawn,
            "before t1 is closed t2's retry can launch"
        );
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert!(w.state.instance_spawn("t2").is_none());
    }

    #[test]
    fn a_closed_branch_is_released_by_a_later_attempt_of_its_task() {
        let mut w = world_with_t2_published();
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        assert_eq!(
            w.state
                .provider_closed()
                .iter()
                .map(|(t, n, _)| (t.as_str(), *n))
                .collect::<Vec<_>>(),
            vec![("t1", 1)]
        );
        // A later attempt of the task (a revision gave it a new instance) ends the Unknown.
        w.push(
            "attempt.reserved",
            json!({"task": "t1", "attempt": 2, "nonce": "n-t1-2", "cause": "initial"}),
            Some("t1"),
            Some(2),
        );
        assert!(w.state.provider_closed().is_empty());
        assert_ne!(
            recovery_class(&w),
            Some(crate::recovery::Class::AbortOnly),
            "the new attempt is a launch to come"
        );
    }

    #[test]
    fn an_instance_a_revision_keeps_stays_closed_and_the_run_stays_at_unknown_unresolved() {
        // t2 is closed. The SPEC revision changes S1 only: t1's running generation is replaced (its new attempt
        // waits for the stop), and t2 — unchanged — keeps its old instance (`unchanged_from_rev`), so the closed
        // generation is still the fan_out's: judged by the instance's task_base, not by the newest plan.
        let mut w = World::start();
        error(&mut w, "t2", 1, "overloaded");
        stop_exit_1(&mut w, "t2", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t2"),
            Some(1),
        );
        w.act(Ev::Edit);
        w.act(Ev::Confirm);
        w.act(Ev::SpecRecord);
        w.act(Ev::SpecMove);
        assert_eq!(w.plans().len(), 2, "the revision's plan is validated");
        assert_eq!(
            w.state
                .provider_closed()
                .iter()
                .map(|(t, n, _)| (t.as_str(), *n))
                .collect::<Vec<_>>(),
            vec![("t2", 1)]
        );
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(
            recovery::of_decision(w.rows(), &w.state.decide()).map(|(class, _)| class),
            Some(crate::recovery::Class::AbortOnly)
        );
    }

    #[test]
    fn a_branch_a_revision_leaves_out_of_the_plan_is_no_longer_closed_unknown() {
        // t2 still runs, so the revision's fan_out is entered while t1 has no instance in it.
        let mut w = World::start();
        w.dropped = Some("t1");
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        assert!(!w.state.provider_closed().is_empty());
        assert!(recovery::provider_closed(w.rows()));
        // A confirmed SPEC revision whose plan no longer has t1.
        w.act(Ev::Edit);
        w.act(Ev::Confirm);
        w.act(Ev::SpecRecord);
        w.act(Ev::SpecMove);
        assert!(
            w.plans()
                .last()
                .is_some_and(|(_, p)| p.tasks.iter().all(|t| t.task_id != "t1")),
            "the revision's plan dropped t1"
        );
        assert!(w.state.provider_closed().is_empty());
        assert!(!recovery::provider_closed(w.rows()));
    }

    #[test]
    fn a_closed_branch_is_judged_by_its_current_instance_not_by_its_task_id() {
        // t2 still runs and t1 is closed. A SPEC revision changes t1's definition only (t2 is kept): the new fan_out
        // gives t1 a new instance (its task_base moves) that has not entered yet — a delta pending after the plan holds
        // every new start. The old t1 generation is no longer this fan_out's closed branch.
        let mut w = World::start();
        w.hold = true;
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        assert!(!w.state.provider_closed().is_empty());
        w.act(Ev::Edit);
        w.act(Ev::Confirm);
        w.act(Ev::SpecRecord);
        w.act(Ev::SpecMove);
        assert!(
            w.plans().len() == 2,
            "the revision's plan is validated: {:?}",
            w.plans().len()
        );
        assert!(
            w.rows().iter().all(|r| !(r.task.as_deref() == Some("t1")
                && matches!(r.payload, Payload::AttemptReserved(ref a) if a.attempt > 1))),
            "t1's new instance has no attempt yet"
        );
        assert_eq!(w.active_path(), "fan_out");
        assert!(
            w.state.provider_closed().is_empty(),
            "decision {:?}",
            w.state.decide()
        );
    }

    #[test]
    fn a_closed_branch_overrides_no_blocks_own_recovery_but_unknown_unresolved_is_abort_only() {
        use crate::recovery::{Class, Exit};
        let mut w = world_with_t2_published();
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        // Whatever block the run shows has its own class and exits, as blocks always do one at a time: an approval
        // of a drift, a raised limit or a restored int HEAD can lead on to a confirmed revision that gives the closed
        // branch a new attempt. Only `unknown_unresolved` — where the closed branch itself stops the run — is
        // abort-only.
        for (block, class, exits) in [
            (
                Blocked::LeaderStatusDrift,
                Class::ResumeClosed,
                vec![Exit::Approve, Exit::Git],
            ),
            (
                Blocked::DecisionCap,
                Class::ResumeClosed,
                vec![Exit::Override, Exit::Continue],
            ),
            (
                Blocked::GateUnavailable,
                Class::ResumeClosed,
                vec![Exit::Env, Exit::Continue],
            ),
            (
                Blocked::IntMoved,
                Class::ResumeClosed,
                vec![Exit::Git, Exit::Continue],
            ),
            (
                Blocked::UnknownUnresolved,
                Class::AbortOnly,
                vec![Exit::Abort],
            ),
        ] {
            assert_eq!(
                recovery::of_decision(w.rows(), &Decision::Blocked(block.clone())),
                Some((class, exits)),
                "{block:?}"
            );
        }
    }

    #[test]
    fn a_revision_cap_with_acks_left_keeps_its_own_approve_exit_beside_a_closed_branch() {
        use crate::recovery::{Class, Exit};
        // max_revisions 0: the first confirmed SPEC revision is the cap, and the run's acks are left. The ack
        // (`approve`) makes the revision that gives the closed branch a new attempt.
        let mut w = World::start_with_revisions(0);
        w.stop("t2", 1);
        w.collect("t2", 1);
        w.drive();
        error(&mut w, "t1", 1, "overloaded");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        w.act(Ev::Edit);
        w.act(Ev::Confirm);
        assert_eq!(w.state.decide(), Decision::Blocked(Blocked::RevisionCap));
        assert!(w.state.revision_ack_due().is_some());
        assert!(recovery::provider_closed(w.rows()));
        assert_eq!(
            recovery::of_decision(w.rows(), &w.state.decide()),
            Some((Class::ResumeClosed, vec![Exit::Approve]))
        );
    }

    #[test]
    fn an_exit_code_observation_is_not_a_provider_report_so_the_closed_category_falls_back_to_unknown()
     {
        let mut w = world_with_t2_published();
        w.push(
            "provider.error",
            json!({"call_id": "call-t1-1", "kind": "worker", "category": "response_incomplete",
                   "retry_after_s": null, "request_id": null, "observed_from": "exit_code",
                   "observed_at": "2026-11-14T00:00:00Z"}),
            Some("t1"),
            Some(1),
        );
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        // No provider report names this closure: the category falls back to `unknown`.
        assert_eq!(
            w.state.provider_closed(),
            vec![("t1".to_owned(), 1, ProviderCategory::Unknown)]
        );
    }

    #[test]
    fn an_api_retry_is_not_what_ended_the_worker() {
        let mut w = world_with_t2_published();
        w.push(
            "provider.error",
            json!({"call_id": "call-t1-1", "kind": "worker", "category": "overloaded",
                   "retry_after_s": null, "request_id": null, "observed_from": "api_retry",
                   "observed_at": "2026-11-14T00:00:00Z"}),
            Some("t1"),
            Some(1),
        );
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.unknown",
            json!({"reason": "provider_error"}),
            Some("t1"),
            Some(1),
        );
        // The category of a closed branch is the one that ended it: here there is none, so `unknown`.
        assert_eq!(
            w.state.provider_closed(),
            vec![("t1".to_owned(), 1, ProviderCategory::Unknown)]
        );
    }

    #[test]
    fn a_non_worker_error_naming_a_task_is_still_provider_unavailable() {
        let mut w = world_with_t2_published();
        w.push(
            "provider.error",
            json!({"call_id": "call-rev-t1", "kind": "reviewer", "category": "overloaded",
                   "retry_after_s": null, "request_id": null, "observed_from": "result",
                   "observed_at": "2026-11-14T00:00:00Z"}),
            Some("t1"),
            Some(1),
        );
        assert!(matches!(
            w.state.decide(),
            Decision::Blocked(Blocked::ProviderUnavailable { .. })
        ));
    }

    #[test]
    fn a_consuming_worker_error_failed_task_retries_that_branch_with_a_new_attempt() {
        let mut w = world_with_t2_published();
        error(&mut w, "t1", 1, "context_limit");
        stop_exit_1(&mut w, "t1", 1);
        w.push(
            "task.failed",
            json!({"cause": "context_limit"}),
            Some("t1"),
            Some(1),
        );
        assert_eq!(w.state.decide(), Decision::Spawn);
        launch_next(&mut w, "t1");
        assert_eq!(w.allocation("t1", 2).map(|a| a.0 > 0), Some(true));
        // The failed attempt counts against max_attempts (2): a second failure retries once more, a third is the cap.
        error(&mut w, "t1", 2, "max_output_tokens");
        stop_exit_1(&mut w, "t1", 2);
        w.push(
            "task.failed",
            json!({"cause": "max_output_tokens"}),
            Some("t1"),
            Some(2),
        );
        launch_next(&mut w, "t1");
        error(&mut w, "t1", 3, "invalid_output");
        stop_exit_1(&mut w, "t1", 3);
        w.push(
            "task.failed",
            json!({"cause": "invalid_output"}),
            Some("t1"),
            Some(3),
        );
        assert_eq!(w.state.decide(), Decision::Blocked(Blocked::AttemptCap));
    }

    #[test]
    fn a_reviewer_error_in_a_fan_out_run_is_still_provider_unavailable() {
        let mut w = world_with_t2_published();
        w.push(
            "provider.error",
            json!({"call_id": "call-rev", "kind": "reviewer", "category": "overloaded",
                   "retry_after_s": null, "request_id": null, "observed_from": "result",
                   "observed_at": "2026-11-14T00:00:00Z"}),
            None,
            None,
        );
        assert!(matches!(
            w.state.decide(),
            Decision::Blocked(Blocked::ProviderUnavailable { .. })
        ));
    }
}

/// A generation a SPEC revision replaced and the controller cancelled, whose original supervisor recorded its
/// quiescent stop receipt, only waits for its collection (`task.unknown{cancelled}`, proposal parallel-fanout §10.3
/// decision 2): it is not unproven, so the recovery view shows the run's own class and exits, not abort-only. The
/// guarantee is only that the old instance does not block `next()` progress. It does not say `continue` closes it:
/// once the task's new attempt is allocated the CLI collector (latest allocation only) leaves the old one open, and
/// it may report `collected[].result=refused` for the newest one. A manual cancel, a cancel without a receipt and a
/// cancel with a non-quiescent receipt stay unproven; so does a ledger where another unresolved branch generation
/// holds a quiescent receipt the collector refuses (`ManagedStopped::collector_accepts`), as `continue` can never close
/// that generation there (INV-9). That refusal check counts only each task's current generation: its latest
/// allocation, not replaced by a SPEC revision (what `collect_branch` and `check_current_task` read). A stale
/// generation a later allocation or a revision replaced is never collected, so its receipt does not keep the run
/// abort-only.
mod superseded_cancel {
    use super::*;
    use crate::recovery::{Class, Exit};

    fn path(events: &[Ev]) -> World {
        let mut w = World::start();
        for e in events {
            w.act(*e);
        }
        w
    }

    /// The revision is planned and t1/1 cancelled while both workers still run.
    fn replaced() -> World {
        path(&[Ev::Edit, Ev::Confirm, Ev::SpecRecord, Ev::SpecMove])
    }

    fn unproven(w: &World) -> bool {
        recovery::managed_unknown_unproven(w.rows())
    }

    fn recovery(w: &World) -> Option<(Class, Vec<Exit>)> {
        recovery::of_decision(w.rows(), &w.state.decide())
    }

    fn cancel(w: &mut World, task: &str, n: u64) {
        w.push(
            "attempt.cancelled",
            json!({"task": task, "attempt": n,
                   "authorized_by": {"kind": "human", "channel": "chat"}}),
            Some(task),
            Some(n),
        );
    }

    /// `t1/1` waits for its collection: replaced, cancelled and stopped; `t2/1` is stopped and kept.
    fn assert_waits_for_collection(w: &World) {
        assert!(w.cancelled("t1", 1) && w.stopped("t1", 1) && !w.resolved("t1", 1));
        // `drive` launched t1/2 right after t1/1's receipt (INV-4 allows it now): t1's current instance is the new
        // one, so `next()` no longer reads t1/1. Only that is guaranteed: the old instance does not block `next()`
        // progress. The CLI collector reads only a task's latest allocation, so it does not close t1/1; its receipt
        // stays in `collectible_branches`, and the collector may pick t1/2 and report `collected[].result=refused`.
        assert!(w.allocation("t1", 2).is_some(), "{:?}", w.path);
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved),
            "{:?}",
            w.path
        );
        assert!(!unproven(w), "{:?}", w.path);
        assert_eq!(
            recovery(w),
            Some((Class::ResumeClosed, vec![Exit::Continue])),
            "{:?}",
            w.path
        );
    }

    /// The SPEC commit and the revised plan cancel t1/1 first; its receipt (interrupted) follows, in either order.
    fn orders() -> [[Ev; 6]; 2] {
        [
            [
                Ev::Edit,
                Ev::Confirm,
                Ev::SpecRecord,
                Ev::SpecMove,
                Ev::Stop1,
                Ev::Stop2,
            ],
            [
                Ev::Edit,
                Ev::Confirm,
                Ev::SpecRecord,
                Ev::SpecMove,
                Ev::Stop2,
                Ev::Stop1,
            ],
        ]
    }

    #[test]
    fn a_replaced_and_cancelled_generation_with_a_quiescent_receipt_waits_for_collection() {
        for order in orders() {
            assert_waits_for_collection(&path(&order));
        }
    }

    #[test]
    fn collecting_the_kept_branch_reaches_done() {
        for order in orders() {
            let mut w = path(&order);
            w.act(Ev::Pub2);
            assert!(
                !matches!(w.state.decide(), Decision::Blocked(_)),
                "{:?}: {:?}",
                w.path,
                w.state.decide()
            );
            // The rest is the controller's own steps; t1/1's collection (`task.unknown{cancelled}`) is one.
            w.complete();
            assert!(w.done(), "{:?}", w.path);
        }
    }

    /// Models an attempt-addressed collection (the model's `collect("t1", 1)`); the CLI collector reads only a
    /// task's latest allocation.
    #[test]
    fn collecting_the_replaced_generation_records_unknown_cancelled_and_publishes_nothing_of_it() {
        let mut w = path(&orders()[0]);
        w.act(Ev::Pub1);
        assert!(w.of("t1", 1, |p| matches!(
            p,
            Payload::TaskUnknown(u) if u.reason == UnknownReason::Cancelled
        )));
        assert!(!w.of("t1", 1, |p| matches!(
            p,
            Payload::TaskPublished(_) | Payload::TaskEvidenced(_)
        )));
        assert!(!unproven(&w));
    }

    #[test]
    fn a_manual_cancel_without_a_spec_revision_stays_unproven() {
        // No SPEC revision replaced t1/1, so the collector closes nothing: `next()` blocks the run as Unknown
        // (a cancelled branch generation never resumes) and no `continue` can end it.
        let mut w = World::start();
        cancel(&mut w, "t1", 1);
        w.stop("t1", 1);
        w.stop("t2", 1);
        w.drive();
        assert!(unproven(&w));
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(recovery(&w), Some((Class::AbortOnly, vec![Exit::Abort])));
    }

    #[test]
    fn a_replaced_cancel_without_a_stop_receipt_stays_unproven() {
        let mut w = replaced();
        assert!(w.cancelled("t1", 1) && !w.stopped("t1", 1));
        w.stop("t2", 1);
        w.drive();
        assert!(unproven(&w));
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(recovery(&w), Some((Class::AbortOnly, vec![Exit::Abort])));
    }

    #[test]
    fn a_replaced_cancel_with_a_non_quiescent_receipt_stays_unproven() {
        let mut w = replaced();
        let (_, invocation, _) = w.allocation("t1", 1).unwrap();
        w.push(
            "managed.stopped",
            json!({"generation": 1, "invocation": invocation, "attempt": 1, "quiescent": false,
                   "exit_code": null, "signal": 9, "interrupted": true, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
            Some("t1"),
            Some(1),
        );
        w.stop("t2", 1);
        w.drive();
        assert!(unproven(&w));
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(recovery(&w), Some((Class::AbortOnly, vec![Exit::Abort])));
    }

    fn launched(w: &World, task: &str) -> u64 {
        w.allocation(task, 1).unwrap().0
    }

    #[test]
    fn a_manual_cancel_of_a_kept_task_after_a_revision_stays_unproven() {
        // t2's instance survives the revision (`generation_kept` is `Some(true)`): its cancel is the host's, not the
        // revision's, so no collection closes it. `next()` still blocks the run as Unknown (a cancelled branch
        // generation never resumes) and the recovery view stays abort-only.
        let mut w = replaced();
        assert_eq!(
            w.state.generation_kept("t2", launched(&w, "t2")),
            Some(true)
        );
        cancel(&mut w, "t2", 1);
        w.stop("t2", 1);
        w.stop("t1", 1);
        w.drive();
        assert!(!replaced_and_cancelled(w.rows(), "t2", 1));
        assert!(replaced_and_cancelled(w.rows(), "t1", 1));
        assert!(unproven(&w));
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(recovery(&w), Some((Class::AbortOnly, vec![Exit::Abort])));
    }

    #[test]
    fn a_cancel_while_a_confirmed_revision_has_no_plan_yet_stays_unproven() {
        // The window of decision 1's `None`: a SPEC rev is confirmed but its plan is not validated, so no generation
        // is known to be replaced. A cancel and a quiescent receipt there are not the revision's.
        let mut w = path(&[Ev::Edit, Ev::Confirm]);
        assert_eq!(w.state.generation_kept("t1", launched(&w, "t1")), None);
        cancel(&mut w, "t1", 1);
        w.stop("t1", 1);
        w.stop("t2", 1);
        assert_eq!(w.state.generation_kept("t1", launched(&w, "t1")), None);
        assert!(!replaced_and_cancelled(w.rows(), "t1", 1));
        assert!(unproven(&w));
        // The run is not blocked yet: it waits on the SPEC commit and the plan, so there is no recovery view.
        assert!(!matches!(w.state.decide(), Decision::Blocked(_)));
        assert_eq!(recovery(&w), None);
    }

    #[test]
    fn a_plan_revision_without_a_spec_confirmation_is_no_replacement() {
        // `generation_kept` is `Some(false)` after a plan that gives t1 a new instance, but no
        // `spec.delta_confirmed` came after the launch: the cancel is not a SPEC revision's.
        let mut w = World::start();
        w.push(
            "plan.validated",
            json!({"rev": 2, "cause": "revision", "spec_rev": 1, "tasks": [
                {"task_id": "t1", "def_digest": "t1:changed", "unchanged_from_rev": null},
                {"task_id": "t2", "def_digest": format!("t2:{S2}"), "unchanged_from_rev": 1}]}),
            None,
            None,
        );
        assert_eq!(
            w.state.generation_kept("t1", launched(&w, "t1")),
            Some(false)
        );
        cancel(&mut w, "t1", 1);
        w.stop("t1", 1);
        assert!(!replaced_and_cancelled(w.rows(), "t1", 1));
        assert!(unproven(&w));
    }

    /// t1/1 is replaced, cancelled and stopped (its receipt is the supervisor's SIGKILL one), t1/2 is launched, and
    /// the kept branch t2/1 ended with a quiescent receipt (a clean one with `patch` applied), uncollected.
    fn kept_branch_ended_with(patch: Value) -> World {
        let mut w = path(&[
            Ev::Edit,
            Ev::Confirm,
            Ev::SpecRecord,
            Ev::SpecMove,
            Ev::Stop1,
        ]);
        assert!(replaced_and_cancelled(w.rows(), "t1", 1) && w.stopped("t1", 1));
        assert!(w.allocation("t1", 2).is_some() && !w.resolved("t1", 1));
        assert!(!w.cancelled("t2", 1) && !w.stopped("t2", 1), "{:?}", w.path);
        let (_, invocation, _) = w.allocation("t2", 1).unwrap();
        let mut receipt = json!({"generation": 1, "invocation": invocation, "attempt": 1, "quiescent": true,
                                 "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false,
                                 "escaped": false, "output_truncated": false, "spawn_errno": null});
        for (k, v) in patch.as_object().unwrap() {
            receipt[k] = v.clone();
        }
        w.push("managed.stopped", receipt, Some("t2"), Some(1));
        w.drive();
        assert!(w.stopped("t2", 1) && !w.resolved("t2", 1) && !w.resolved("t1", 1));
        w
    }

    #[test]
    fn a_kept_branch_with_a_receipt_the_collector_refuses_keeps_the_run_abort_only() {
        // The CLI collector refuses an interrupted receipt (`Err(unknown())`) every time, so `continue` would close
        // nothing here: the exemption of t1/1 must not turn this ledger into `ResumeClosed[continue]` (INV-9).
        let w =
            kept_branch_ended_with(json!({"exit_code": null, "signal": 15, "interrupted": true}));
        assert!(unproven(&w), "{:?}", w.path);
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved)
        );
        assert_eq!(recovery(&w), Some((Class::AbortOnly, vec![Exit::Abort])));
    }

    #[test]
    fn each_flag_the_collector_refuses_keeps_the_run_abort_only() {
        for patch in [
            json!({"interrupted": true}),
            json!({"escaped": true}),
            json!({"output_truncated": true}),
            json!({"spawn_errno": 2}),
        ] {
            let w = kept_branch_ended_with(patch.clone());
            assert!(unproven(&w), "{patch}");
            assert_eq!(
                recovery(&w),
                Some((Class::AbortOnly, vec![Exit::Abort])),
                "{patch}"
            );
        }
    }

    #[test]
    fn a_kept_branch_with_a_clean_receipt_keeps_waiting_for_collection() {
        // Control: the same ledger with a receipt the collector accepts, including one the collector turns into
        // `task.failed` (a signal, a timeout, a non-zero exit), keeps the exemption.
        for patch in [
            json!({}),
            json!({"exit_code": 1}),
            json!({"exit_code": null, "signal": 9}),
            json!({"timed_out": true}),
        ] {
            let w = kept_branch_ended_with(patch.clone());
            assert!(!unproven(&w), "{patch}");
            assert_eq!(
                w.state.decide(),
                Decision::Blocked(Blocked::UnknownUnresolved),
                "{patch}"
            );
            assert_eq!(
                recovery(&w),
                Some((Class::ResumeClosed, vec![Exit::Continue])),
                "{patch}"
            );
        }
    }

    /// `kept_branch_ended_with(interrupted)`, but t1/2 (the new instance of the replaced task) stopped clean and is
    /// still uncollected: `continue` can collect and publish it while t2/1's refused receipt keeps its branch running.
    fn refused_kept_branch_beside_an_uncollected_new_generation() -> World {
        let mut w = World::start();
        w.uncollected = Some(("t1", 2));
        for e in [
            Ev::Edit,
            Ev::Confirm,
            Ev::SpecRecord,
            Ev::SpecMove,
            Ev::Stop1,
        ] {
            w.act(e);
        }
        assert!(w.allocation("t1", 2).is_some() && w.stopped("t1", 2) && !w.resolved("t1", 2));
        assert!(replaced_and_cancelled(w.rows(), "t1", 1) && !w.resolved("t1", 1));
        let (_, invocation, _) = w.allocation("t2", 1).unwrap();
        w.push(
            "managed.stopped",
            json!({"generation": 1, "invocation": invocation, "attempt": 1, "quiescent": true,
                   "exit_code": null, "signal": 15, "interrupted": true, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
            Some("t2"),
            Some(1),
        );
        w
    }

    #[test]
    fn a_refused_receipt_beside_a_collectible_generation_is_not_abort_only() {
        // `continue` collects t1/2 (`collect_branch` reads t1's latest allocation), and `next()` then moves t1 on
        // to verify while t2/1's refused receipt only keeps its own branch running. Abort-only would hide that exit.
        let w = refused_kept_branch_beside_an_uncollected_new_generation();
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved),
            "{:?}",
            w.path
        );
        assert!(!unproven(&w), "{:?}", w.path);
        assert_eq!(
            recovery(&w),
            Some((Class::ResumeClosed, vec![Exit::Continue])),
            "{:?}",
            w.path
        );
        // `continue`'s collection of t1/2 moves t1 on (its edges are taken), though the run stays blocked on t2/1's
        // refused receipt: the view hid no exit `continue` has.
        let mut w = w;
        let edges = |w: &World| {
            w.rows()
                .iter()
                .filter(|r| {
                    r.task.as_deref() == Some("t1") && matches!(r.payload, Payload::EdgeTaken(_))
                })
                .count()
        };
        let before = edges(&w);
        w.collect("t1", 2);
        w.drive();
        assert!(w.resolved("t1", 2) && edges(&w) > before, "{:?}", w.path);
    }

    #[test]
    fn a_dropped_replaced_task_with_a_refused_receipt_beside_it_is_abort_only() {
        // t1/1 is replaced and cancelled and the host edits the SPEC again, so the pending delta holds t1/2's start
        // and t1/1 stays t1's latest allocation. t2/1 stops with a receipt the collector refuses. Rev 3 then drops t1
        // and keeps t2. `continue` closes t1/1 as `task.unknown{cancelled}`, but `next()` reads only a provider-error
        // `task.unknown`, so that close changes nothing: the run stays blocked and `continue` cannot move it. The
        // replaced generation is not collectible, so the refused t2/1 makes the view abort-only (INV-9). The World
        // reaches this pre-close ledger; in the CLI the supervisor closes its replaced-and-cancelled branch right after
        // the receipt, so it needs the supervisor to die in between. After the close the view falls back to the
        // pre-existing lone-refused-receipt gap (`..._classified_as_before`).
        let mut w = replaced();
        assert!(w.cancelled("t1", 1) && w.allocation("t1", 2).is_none());
        // The host edits the SPEC again: the pending delta holds t1/2's start (the World's `hold` path, here pushed
        // after the cancel because `drive` records no cancel while a delta is pending).
        let n = w.observations();
        w.push(
            "spec.observed",
            json!({"observation_seq": n + 1, "artifact_digest": "A3", "delta_digest": "D3",
                   "items": [w.delta()], "secret_shaped": false}),
            None,
            None,
        );
        w.act(Ev::Stop1);
        // t1/1: replaced, cancelled, stopped with the supervisor's SIGKILL receipt, still t1's latest allocation.
        assert!(replaced_and_cancelled(w.rows(), "t1", 1) && w.stopped("t1", 1));
        assert!(
            w.allocation("t1", 2).is_none() && !w.resolved("t1", 1),
            "{:?}",
            w.path
        );
        assert!(w.rows().iter().any(|r| r.task.as_deref() == Some("t1")
            && matches!(&r.payload, Payload::ManagedStopped(x)
                if x.quiescent && x.interrupted && x.signal == Some(9))));
        assert!(
            crate::specdelta::pending(w.rows()).is_some(),
            "the hold's delta is pending"
        );
        // t2/1: a quiescent receipt the collector refuses.
        let (_, invocation, _) = w.allocation("t2", 1).unwrap();
        w.push(
            "managed.stopped",
            json!({"generation": 1, "invocation": invocation, "attempt": 1, "quiescent": true,
                   "exit_code": null, "signal": 15, "interrupted": true, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
            Some("t2"),
            Some(1),
        );
        // Rev 3: the host deletes S1 and confirms it; the plan drops t1 and keeps t2.
        w.dropped = Some("t1");
        let delta = json!({"kind": "deleted", "spec_id": "S1", "requirement_before": S1_NEW,
                           "requirement_after": null, "verifier": {"kind": "test", "target": "test_s1"}});
        let n = w.observations();
        w.push(
            "spec.observed",
            json!({"observation_seq": n + 1, "artifact_digest": "A4", "delta_digest": "D4",
                   "items": [delta.clone()], "secret_shaped": false}),
            None,
            None,
        );
        w.push(
            "spec.delta_confirmed",
            json!({"rev": 3, "supersedes_rev": 2, "items": [delta], "delta_digest": "D4",
                   "artifact_digest": "A4", "authorized_by": {"kind": "human", "channel": "chat"},
                   "recorded_by": {"kind": "agent"}}),
            None,
            None,
        );
        w.push(
            "spec.observed",
            json!({"observation_seq": n + 2, "artifact_digest": "A4", "delta_digest": null,
                   "items": [], "secret_shaped": false}),
            None,
            None,
        );
        w.drive();
        assert_eq!(
            w.plans().len(),
            3,
            "rev 3's plan is validated: {:?}",
            w.path
        );
        assert!(
            w.plans()
                .last()
                .is_some_and(|(_, p)| p.tasks.iter().all(|t| t.task_id != "t1")
                    && p.tasks.iter().any(|t| t.task_id == "t2")),
            "rev 3's plan drops t1 and keeps t2"
        );
        assert!(replaced_and_cancelled(w.rows(), "t1", 1) && !w.resolved("t1", 1));
        assert!(w.allocation("t1", 2).is_none(), "{:?}", w.path);
        assert!(w.stopped("t2", 1) && !w.resolved("t2", 1) && !w.cancelled("t2", 1));
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved),
            "{:?}",
            w.path
        );
        assert!(unproven(&w), "{:?}", w.path);
        assert_eq!(
            recovery(&w),
            Some((Class::AbortOnly, vec![Exit::Abort])),
            "{:?}",
            w.path
        );
    }

    const S2_NEW: &str = "task two adds its file under src/b, twice";

    /// The path of `kept_branch_ended_with(interrupted)` plus a second SPEC revision that keeps t1 and changes t2: the
    /// stale t2/1 (interrupted receipt, quiescent, never cancelled, so it does not block t2's new reservation) is
    /// replaced by t2/2, which stopped cleanly and waits for its collection.
    fn second_revision_replaces_the_refused_branch() -> World {
        let mut w =
            kept_branch_ended_with(json!({"exit_code": null, "signal": 15, "interrupted": true}));
        let t2_launch = w.allocation("t2", 1).unwrap().0;
        assert_eq!(w.state.generation_kept("t2", t2_launch), Some(true));
        w.uncollected = Some(("t2", 2));
        let delta = json!({"kind": "modified", "spec_id": "S2", "requirement_before": S2,
                           "requirement_after": S2_NEW, "verifier": {"kind": "test", "target": "test_s2"}});
        let n = w.observations();
        w.push(
            "spec.observed",
            json!({"observation_seq": n + 1, "artifact_digest": "A3", "delta_digest": "D3",
                   "items": [delta.clone()], "secret_shaped": false}),
            None,
            None,
        );
        w.push(
            "spec.delta_confirmed",
            json!({"rev": 3, "supersedes_rev": 2, "items": [delta], "delta_digest": "D3",
                   "artifact_digest": "A3", "authorized_by": {"kind": "human", "channel": "chat"},
                   "recorded_by": {"kind": "agent"}}),
            None,
            None,
        );
        w.push(
            "spec.observed",
            json!({"observation_seq": n + 2, "artifact_digest": "A3", "delta_digest": null,
                   "items": [], "secret_shaped": false}),
            None,
            None,
        );
        w.drive();
        w
    }

    #[test]
    fn a_stale_refused_receipt_of_a_replaced_kept_branch_does_not_keep_the_run_abort_only() {
        // t1/1 is replaced and cancelled (the exemption); t2/1 ended with a receipt the collector refuses, but the next
        // SPEC revision replaced t2 too, and t2/2 is its latest generation. `collect_branch` reads only the latest
        // allocation of a task, so it collects t2/2 and never looks at t2/1: `continue` can close the run.
        let w = second_revision_replaces_the_refused_branch();
        let t2_old = w.allocation("t2", 1).unwrap().0;
        assert_eq!(w.state.generation_kept("t2", t2_old), Some(false));
        // Rev 3 keeps t1 (so t1/2 is still current) and t2/2 carries a receipt the collector accepts.
        let t1_new = w.allocation("t1", 2).unwrap().0;
        let t2_new = w.allocation("t2", 2).unwrap().0;
        assert_eq!(w.state.generation_kept("t1", t1_new), Some(true));
        assert_eq!(w.state.generation_kept("t2", t2_new), Some(true));
        assert!(w.rows().iter().any(|r| r.task.as_deref() == Some("t2")
            && r.attempt == Some(2)
            && matches!(&r.payload, Payload::ManagedStopped(x) if x.collector_accepts())));
        assert!(w.allocation("t2", 2).is_some() && w.allocation("t2", 3).is_none());
        assert!(w.stopped("t2", 2) && !w.resolved("t2", 2) && !w.cancelled("t2", 1));
        assert!(w.stopped("t2", 1) && !w.resolved("t2", 1) && w.resolved("t1", 2));
        assert!(replaced_and_cancelled(w.rows(), "t1", 1) && !w.resolved("t1", 1));
        assert_eq!(
            w.state.decide(),
            Decision::Blocked(Blocked::UnknownUnresolved),
            "{:?}",
            w.path
        );
        assert!(!unproven(&w), "{:?}", w.path);
        assert_eq!(
            recovery(&w),
            Some((Class::ResumeClosed, vec![Exit::Continue])),
            "{:?}",
            w.path
        );
    }

    #[test]
    fn a_replaced_refused_branch_with_no_new_generation_yet_is_not_refused() {
        // A predicate test: the ledger before t2/2 is launched (its reservation is recorded, so `decide()` is `Spawn`
        // and the recovery view is not consulted). t2/1 is still t2's latest allocation but the revision replaced it
        // (`generation_kept == Some(false)`), so the collector refuses it for being replaced (`check_current_task`)
        // whatever its receipt says. It must not count as a refusal, so the exemption of t1/1 stays; t1/1 is not
        // collectible either (t1/2 is its task's latest and is published), so only the `generation_kept` clause
        // separates this from abort-only.
        let w = second_revision_replaces_the_refused_branch();
        let (launch2, _, _) = w.allocation("t2", 2).unwrap();
        let before: Vec<Record> = w
            .rows()
            .iter()
            .filter(|r| r.seq < launch2)
            .cloned()
            .collect();
        let t2_old = w.allocation("t2", 1).unwrap().0;
        assert_eq!(fold(&before).generation_kept("t2", t2_old), Some(false));
        assert!(
            !before
                .iter()
                .any(|r| matches!(r.payload, Payload::ManagedAllocated(_))
                    && r.task.as_deref() == Some("t2")
                    && r.seq > t2_old)
        );
        assert!(replaced_and_cancelled(&before, "t1", 1));
        assert!(
            before.iter().any(|r| r.task.as_deref() == Some("t1")
                && matches!(r.payload, Payload::TaskPublished(_)))
        );
        assert_eq!(fold(&before).decide(), Decision::Spawn);
        assert!(!recovery::managed_unknown_unproven(&before));
    }

    #[test]
    fn a_refused_receipt_of_a_non_latest_generation_is_not_abort_only() {
        // A ledger-level case (a later allocation of a kept task while its earlier one is unresolved is not one
        // `next()` produces): the collector reads t2's latest allocation t2/2, whose receipt is clean, and never
        // looks at t2/1. t2/1 is still `generation_kept == Some(true)`, so only "latest" excludes it.
        let mut w =
            kept_branch_ended_with(json!({"exit_code": null, "signal": 15, "interrupted": true}));
        assert!(unproven(&w));
        let t2_old = w.allocation("t2", 1).unwrap().0;
        // The reservation the collector requires before it reads a later generation (`check_current_task`).
        w.push(
            "attempt.reserved",
            json!({"task": "t2", "attempt": 2, "nonce": "n-t2-2", "cause": "retry"}),
            Some("t2"),
            Some(2),
        );
        w.push(
            "managed.allocated",
            json!({"generation": 2, "invocation": "i-t2-2", "attempt": 2, "path": "/g/t2-2",
                   "base_oid": "b0", "task_ref": "refs/heads/af/r/t2-a2/head",
                   "expected_integration": "b0", "manifest_digest": "m"}),
            Some("t2"),
            Some(2),
        );
        w.push(
            "managed.stopped",
            json!({"generation": 2, "invocation": "i-t2-2", "attempt": 2, "quiescent": true,
                   "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false,
                   "escaped": false, "output_truncated": false, "spawn_errno": null}),
            Some("t2"),
            Some(2),
        );
        assert_eq!(w.state.generation_kept("t2", t2_old), Some(true));
        assert!(!unproven(&w), "{:?}", w.path);
        // The same once t2/2 is collected too: nothing is collectible then, so the "latest" clause alone keeps the
        // stale t2/1 refusal from making the run abort-only.
        w.push(
            "task.published",
            json!({"generation": 2, "invocation": "i-t2-2", "attempt": 2, "candidate": "c-t2-2",
                   "tree_hash": "Tc-t2-2", "base_oid": "b0", "task_ref": "refs/heads/af/r/t2-a2/head",
                   "changed_paths": ["src/x"], "changed_paths_digest": "d",
                   "changed_paths_truncated": false}),
            Some("t2"),
            Some(2),
        );
        assert!(w.resolved("t2", 2) && !w.resolved("t2", 1));
        assert!(!unproven(&w), "{:?}", w.path);
    }

    #[test]
    fn a_lone_refused_receipt_without_a_replaced_generation_is_abort_only() {
        for refusal in [
            json!({"exit_code": null, "signal": 15, "interrupted": true}),
            json!({"exit_code": 0, "signal": null, "escaped": true}),
            json!({"exit_code": 0, "signal": null, "output_truncated": true}),
            json!({"exit_code": null, "signal": null, "spawn_errno": 2}),
        ] {
            let mut w = World::start();
            w.stop("t1", 1);
            let (_, invocation, _) = w.allocation("t2", 1).unwrap();
            let mut payload = json!({
                "generation": 1, "invocation": invocation, "attempt": 1, "quiescent": true,
                "exit_code": 0, "signal": null, "interrupted": false, "timed_out": false,
                "escaped": false, "output_truncated": false, "spawn_errno": null
            });
            for (k, v) in refusal.as_object().unwrap() {
                payload[k] = v.clone();
            }
            w.push("managed.stopped", payload, Some("t2"), Some(1));
            assert!(
                !w.rows()
                    .iter()
                    .any(|r| matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
            );
            assert!(!unproven(&w), "collectible t1/1 remains: {refusal}");
            assert_eq!(
                recovery(&w),
                Some((Class::ResumeClosed, vec![Exit::Continue])),
                "{refusal}"
            );
            w.collect("t1", 1);
            w.drive();
            assert!(w.resolved("t1", 1), "{refusal}");
            assert_eq!(
                w.state.decide(),
                Decision::Blocked(Blocked::UnknownUnresolved),
                "{refusal}"
            );
            assert!(
                unproven(&w),
                "lone refused t2/1 must be unproven: {refusal}"
            );
            assert_eq!(
                recovery(&w),
                Some((Class::AbortOnly, vec![Exit::Abort])),
                "{refusal}"
            );
        }
    }

    #[test]
    fn the_collector_accepts_only_a_clean_quiescent_receipt() {
        let w = kept_branch_ended_with(json!({}));
        let receipt = |w: &World| {
            w.rows()
                .iter()
                .find_map(|r| match &r.payload {
                    Payload::ManagedStopped(s) if r.task.as_deref() == Some("t2") => {
                        Some(s.clone())
                    }
                    _ => None,
                })
                .unwrap()
        };
        let clean = receipt(&w);
        assert!(clean.collector_accepts());
        // A signal, a timeout and a non-zero exit are collected as `task.failed`, not refused.
        for accepted in [
            crate::record::ManagedStopped {
                exit_code: Some(1),
                ..clean.clone()
            },
            crate::record::ManagedStopped {
                signal: Some(9),
                ..clean.clone()
            },
            crate::record::ManagedStopped {
                timed_out: true,
                ..clean.clone()
            },
        ] {
            assert!(accepted.collector_accepts(), "{accepted:?}");
        }
        for refused in [
            crate::record::ManagedStopped {
                quiescent: false,
                ..clean.clone()
            },
            crate::record::ManagedStopped {
                interrupted: true,
                ..clean.clone()
            },
            crate::record::ManagedStopped {
                escaped: true,
                ..clean.clone()
            },
            crate::record::ManagedStopped {
                output_truncated: true,
                ..clean.clone()
            },
            crate::record::ManagedStopped {
                spawn_errno: Some(2),
                ..clean.clone()
            },
        ] {
            assert!(!refused.collector_accepts(), "{refused:?}");
        }
    }

    #[test]
    fn a_plan_revision_after_a_confirmed_spec_without_a_cancel_is_no_replacement() {
        // A ledger-level negative: the replaced ledger with its `attempt.cancelled` records removed. A SPEC revision
        // was confirmed after the launch and the new plan gives t1 a new instance, but no cancel is recorded, so the
        // generation is not "replaced and cancelled" and gets no exemption. (The CLI collector would not close it
        // either: it is not the kept current generation.)
        let full = path(&orders()[0]);
        assert!(replaced_and_cancelled(full.rows(), "t1", 1));
        let uncancelled: Vec<Record> = full
            .rows()
            .iter()
            .filter(|r| !matches!(r.payload, Payload::AttemptCancelled(_)))
            .cloned()
            .collect();
        let launch = full.allocation("t1", 1).unwrap().0;
        assert!(
            uncancelled
                .iter()
                .any(|r| r.seq > launch && matches!(r.payload, Payload::SpecDeltaConfirmed(_)))
        );
        assert_eq!(
            fold(&uncancelled).generation_kept("t1", launch),
            Some(false)
        );
        assert!(!replaced_and_cancelled(&uncancelled, "t1", 1));
    }

    #[test]
    fn replaced_and_cancelled_is_true_only_for_a_replaced_cancelled_generation() {
        let w = path(&orders()[0]);
        assert!(replaced_and_cancelled(w.rows(), "t1", 1));
        // t2/1 is kept (its task's instance is unchanged) and was never cancelled.
        assert!(!replaced_and_cancelled(w.rows(), "t2", 1));
        // t1/2 (the new instance's attempt) is launched and published here, but never cancelled.
        assert!(!replaced_and_cancelled(w.rows(), "t1", 2));

        let mut manual = World::start();
        cancel(&mut manual, "t1", 1);
        assert!(!replaced_and_cancelled(manual.rows(), "t1", 1));
    }
}

mod exhaustive_ext;
