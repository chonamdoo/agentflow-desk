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
            self.collect(task, n);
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
        (160, 834, 154, 60),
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

mod exhaustive_ext;
