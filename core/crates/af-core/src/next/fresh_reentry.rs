#![cfg(test)]

use super::*;
use crate::ledger::Record;
use crate::record::parse_payload;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;
use serde_json::{Value, json};

fn controller() -> crate::record::Actor {
    serde_json::from_value(json!({"kind": "controller"})).unwrap()
}

struct Run {
    state: State,
    seq: u64,
    invocations: u64,
    sha: String,
}

impl Run {
    fn push(&mut self, kind: &str, payload: Value) {
        self.seq += 1;
        let payload = parse_payload(kind, payload).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let record = Record {
            seq: self.seq,
            ts: "t".into(),
            kind: kind.into(),
            task: None,
            attempt: None,
            actor: controller(),
            payload,
            hash: String::new(),
        };
        self.state.apply(&record);
    }

    fn start(graph: &graph::Graph, review_rounds_max: u64) -> Run {
        let mut run = Run {
            state: State::default(),
            seq: 0,
            invocations: 0,
            sha: String::new(),
        };
        run.push(
            "run.created",
            json!({"kit_version": "x", "render_format": "r", "pricing_digest": "d",
                   "prompt_protocol_digest": "d", "providers": [],
                   "host_compat": {"host": "claude", "registered": true, "roles": []},
                   "enforcement": "none", "integration_base_oid": "b0", "cost": {"coverage": "c"},
                   "security_digest": "S"}),
        );
        run.push(
            "policy.pinned",
            json!({"max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": review_rounds_max,
                   "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
                   "max_node_invocations": null, "provider_retry": {"max": 3, "backoff_s": [1]},
                   "verify": {"rerun_on_fail": 0}, "changed_paths_max": 10}),
        );
        let mut pin = json!({"id": graph.id, "version": graph.version, "digest_source": "d",
            "digest_expanded": graph::expand(graph).digest(),
            "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
            "loader_format": "1", "source": null, "eval_status": "candidate",
            "selected_by": "explicit"});
        if graph::builtin(&graph.id, graph.version).is_none() {
            pin["definition"] = graph.to_value();
        }
        run.push(
            "bundle.pinned",
            json!({"graph": pin,
                   "team": null, "skills": {}, "skills_placements": {},
                   "profile": {"stacks": [{"id": "default", "profile": "p", "digest": "d", "root": ".",
                                           "provision_root": ".", "depends_on": [], "gates_always": false,
                                           "selected_by": "explicit", "overrides_team": false,
                                           "ignored_overrides": [], "signals": []}],
                               "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                               "detect_rules_digest": "d", "stacks_declaration_digest": "d",
                               "effective_digest": "d"}}),
        );
        run.push(
            "spec.baselined",
            json!({"rev": 1, "cause": "initial", "artifact_path": "s", "artifact_digest": "d",
                   "items": []}),
        );
        run.push(
            "plan.validated",
            json!({"rev": 1, "cause": "initial", "spec_rev": 1,
                   "tasks": [{"task_id": "t1", "def_digest": "d1"}]}),
        );
        run
    }

    fn next_id(&mut self) -> String {
        self.invocations += 1;
        format!("i{}", self.invocations)
    }

    fn enter(&mut self, path: &str, kind: &str) -> String {
        let id = self.next_id();
        self.push(
            "node.entered",
            json!({"invocation": id, "path": path, "kind": kind, "scope": "run",
                   "cause": "start", "inputs": {}}),
        );
        id
    }

    fn rework_spent(&mut self) {
        let id = self.next_id();
        self.push(
            "edge.taken",
            json!({"from_invocation": "i0", "key": "request-changes", "facts": [],
                   "to_path": "work", "to_invocation": id, "class": "rework",
                   "collector": "work", "round": 1, "inputs": {}, "kit_version": "x"}),
        );
    }

    fn tree(&mut self, sha: &str) {
        self.sha = sha.to_owned();
        self.push(
            "evidence.tree",
            json!({"sha": sha, "clean": true, "diff": {"base_oid": "b0", "target_oid": sha},
                   "changed_paths": ["src/x"], "changed_paths_digest": "d",
                   "changed_paths_truncated": false, "tree_hash": format!("T{sha}")}),
        );
    }

    fn verify(&mut self, sha: &str) {
        self.push(
            "evidence.verify",
            json!({"sha": sha, "tree_hash": format!("T{sha}"), "result": "green",
                   "stack_id": "default", "flaky": false}),
        );
    }

    fn test_first(&mut self, invocation: &str, sha: &str) {
        self.push(
            "evidence.test_first",
            json!({"task": "t1", "node_invocation": invocation, "kind": "new", "test_ids": ["t"],
                   "closure_digest": "d", "baseline": {"sha": "b0", "result": "absent"},
                   "red": {"sha": "r", "closure_blobs": {}},
                   "green": {"sha": sha, "verify_seq": 1}}),
        );
    }

    fn contract(&mut self, invocation: &str, sha: &str) {
        self.push(
            "evidence.contract",
            json!({"task": "t1", "node_invocation": invocation, "closure_digest": "d",
                   "base": {"sha": "b0", "verify_seq": 1}, "head": {"sha": sha, "verify_seq": 2},
                   "base_cases": 2, "cases_lost": 0, "broken": []}),
        );
    }

    fn gate_evidence(&mut self, gate: &str, invocation: &str, sha: &str) {
        match gate {
            "test_first" => self.test_first(invocation, sha),
            "contract" => self.contract(invocation, sha),
            other => panic!("no evidence for {other}"),
        }
    }

    fn approvals(&mut self, sha: &str) {
        for reviewer in ["a", "b"] {
            self.push(
                "evidence.review",
                json!({"sha": sha, "tree_hash": format!("T{sha}"), "verdict": "approve",
                       "reviewer": reviewer,
                       "provenance": {"provider_path": "p", "provider_version": "1",
                                      "provider_digest": "d", "template_digest": "d",
                                      "render_format": "r"}}),
            );
        }
    }

    fn integrity(&mut self, sha: &str) {
        self.push(
            "evidence.integrity",
            json!({"sha": sha, "tree_hash": format!("T{sha}"), "ok": true, "flags": {}}),
        );
    }

    fn commit(&mut self) {
        let id = self.next_id();
        self.push(
            "attempt.reserved",
            json!({"task": "t1", "attempt": 1, "nonce": id, "cause": "initial"}),
        );
        self.tree(&format!("c{id}"));
    }

    fn decision(&self) -> Decision {
        self.state.decide()
    }

    fn take(&mut self) -> EdgePlan {
        let Effect::Edge { edge, .. } = self.state.next_step().effect else {
            panic!("no edge to take at {:?}", self.decision());
        };
        self.push("edge.taken", edge_payload(&edge, "x"));
        edge
    }

    fn settle(&mut self) -> Vec<String> {
        let mut path = Vec::new();
        for _ in 0..32 {
            if let Some((invocation, sha)) = self.state.test_first_job() {
                self.test_first(&invocation, &sha);
                continue;
            }
            if let Some((invocation, sha)) = self.state.contract_job() {
                self.contract(&invocation, &sha);
                continue;
            }
            match self.decision() {
                Decision::Advance { .. } => path.push(self.take().to_path),
                Decision::Verify { sha, .. } => self.verify(&sha),
                Decision::Spawn => self.commit(),
                Decision::Review => {
                    let sha = self.sha.clone();
                    self.approvals(&sha);
                    self.integrity(&sha);
                }
                Decision::Done => return path,
                other => panic!("stuck at {other:?} after {path:?}"),
            }
        }
        panic!("no fixed point after {path:?}");
    }

    fn reviewing(graph: &graph::Graph, gate: Option<(&str, &str)>, rounds: u64) -> Run {
        let mut run = Run::start(graph, rounds);
        run.tree("s1");
        if let Some((path, kind)) = gate {
            let id = run.enter(path, kind);
            run.gate_evidence(path, &id, "s1");
        }
        run.enter("verify", "verify");
        run.verify("s1");
        run.enter("review", "review");
        run
    }

    fn at_done(graph: &graph::Graph, gate: Option<(&str, &str)>) -> Run {
        let mut run = Run::reviewing(graph, gate, 3);
        run.approvals("s1");
        run.integrity("s1");
        run.enter("spec_check", "spec_check");
        run.enter("done", "done");
        run
    }

    fn commit_during_review_then_done(graph: &graph::Graph, gate: (&str, &str)) -> Run {
        let mut run = Run::reviewing(graph, Some(gate), 3);
        run.tree("s2");
        run.verify("s2");
        run.approvals("s2");
        run.integrity("s2");
        run.enter("spec_check", "spec_check");
        run.enter("done", "done");
        run
    }
}

#[test]
fn a_custom_flow_with_a_side_repair_step_reaches_done() {
    let mut g = graph::bugfix_stage1();
    g.id = "custom".into();
    for n in g.nodes.iter_mut().filter(|n| n.name == "plan") {
        n.params.remove("max_tasks");
    }
    let mut fix = g.nodes.iter().find(|n| n.name == "work").unwrap().clone();
    fix.name = "fix".into();
    fix.collector = false;
    fix.rounds_max = None;
    g.nodes.push(fix);
    for e in g.edges.iter_mut() {
        if e.from == "test_first" && e.key == "missing" {
            e.to = "fix".into();
        }
    }
    g.edges.push(graph::Edge {
        from: "fix".into(),
        key: "exited".into(),
        to: "verify".into(),
    });
    assert_eq!(graph::validate_custom(&graph::expand(&g), None), Vec::new());

    let mut run = Run::start(&g, 3);
    run.tree("s1");
    let id = run.enter("test_first", "test_first");
    run.test_first(&id, "s0");
    assert_eq!(run.take().to_path, "fix");
    assert_eq!(
        run.settle(),
        vec![
            "verify",
            "review",
            "test_first",
            "verify",
            "review",
            "spec_check",
            "done"
        ]
    );
    assert_eq!(run.decision(), Decision::Done);
}

fn advance(node: &str, key: &str, to: &str) -> Decision {
    Decision::Advance {
        node: node.into(),
        key: key.into(),
        to: to.into(),
    }
}

fn gated() -> Vec<(graph::Graph, (&'static str, &'static str))> {
    vec![
        (graph::bugfix_stage1(), ("test_first", "test_first")),
        (graph::refactor_stage1(), ("contract", "contract")),
    ]
}

#[test]
fn a_review_at_a_verified_head_with_fresh_gates_asks_for_the_reviewers() {
    for (g, gate) in gated() {
        let run = Run::reviewing(&g, Some(gate), 3);
        assert_eq!(run.decision(), Decision::Review, "{}", g.id);
    }
}

#[test]
fn a_commit_during_review_goes_back_to_the_earliest_fresh_gate() {
    for (g, gate) in gated() {
        let mut run = Run::reviewing(&g, Some(gate), 3);
        run.tree("s2");
        assert_eq!(
            run.decision(),
            advance("review", "stale", gate.0),
            "{}",
            g.id
        );
    }
}

#[test]
fn review_stale_spends_no_review_round() {
    for (g, gate) in gated() {
        let mut run = Run::start(&g, 1);
        run.rework_spent();
        run.tree("s1");
        let id = run.enter(gate.0, gate.1);
        run.gate_evidence(gate.0, &id, "s1");
        run.enter("verify", "verify");
        run.verify("s1");
        run.enter("review", "review");
        run.tree("s2");
        let Effect::Edge { edge, .. } = run.state.next_step().effect else {
            panic!("{}: no edge at {:?}", g.id, run.decision());
        };
        assert_eq!(edge.key, "stale", "{}", g.id);
        assert_eq!(edge.to_path, gate.0, "{}", g.id);
        assert_eq!(edge.class, graph::Class::Rework, "{}", g.id);
        assert_eq!(edge.collector, None, "{}", g.id);
        assert_eq!(edge.round, None, "{}", g.id);
    }
}

#[test]
fn a_commit_during_review_in_core_stage1_still_asks_the_inline_verify() {
    let g = graph::core_stage1();
    let mut run = Run::reviewing(&g, None, 3);
    run.tree("s2");
    assert_eq!(
        run.decision(),
        Decision::Verify {
            sha: "s2".into(),
            stacks: vec!["default".into()]
        }
    );
}

#[test]
fn a_commit_after_done_goes_back_to_the_earliest_fresh_gate() {
    for (g, gate) in gated() {
        let mut run = Run::at_done(&g, Some(gate));
        assert_eq!(run.decision(), Decision::Done, "{}", g.id);
        run.tree("s2");
        assert_eq!(run.decision(), advance("done", "stale", gate.0), "{}", g.id);
        let Effect::Edge { edge, .. } = run.state.next_step().effect else {
            panic!("{}: no edge", g.id);
        };
        assert_eq!(edge.class, graph::Class::Rework, "{}", g.id);
        assert_eq!(edge.collector.as_deref(), Some("work"), "{}", g.id);
        assert_eq!(edge.round, Some(1), "{}", g.id);
    }
}

#[test]
fn a_commit_after_done_in_core_stage1_goes_back_to_verify() {
    let g = graph::core_stage1();
    let mut run = Run::at_done(&g, None);
    assert_eq!(run.decision(), Decision::Done);
    run.tree("s2");
    assert_eq!(run.decision(), advance("done", "stale", "verify"));
}

#[test]
fn done_entered_after_a_commit_without_fresh_gate_evidence_is_stale_not_done() {
    for (g, gate) in gated() {
        let run = Run::commit_during_review_then_done(&g, gate);
        assert_eq!(run.decision(), advance("done", "stale", gate.0), "{}", g.id);
    }
}

#[test]
fn done_entered_after_a_commit_in_core_stage1_without_a_green_verify_is_stale() {
    let g = graph::core_stage1();
    let mut run = Run::reviewing(&g, None, 3);
    run.tree("s2");
    run.approvals("s2");
    run.integrity("s2");
    run.enter("spec_check", "spec_check");
    run.enter("done", "done");
    assert_eq!(run.decision(), advance("done", "stale", "verify"));
}

#[test]
fn a_stale_done_walks_the_gates_again_and_reaches_done() {
    for (g, gate) in gated() {
        let mut run = Run::commit_during_review_then_done(&g, gate);
        let path = run.settle();
        assert_eq!(
            path,
            vec![gate.0, "verify", "review", "spec_check", "done"],
            "{}",
            g.id
        );
        assert_eq!(run.decision(), Decision::Done, "{}", g.id);
    }
}

#[test]
fn a_stale_review_walks_the_gates_again_and_reaches_done() {
    for (g, gate) in gated() {
        let mut run = Run::reviewing(&g, Some(gate), 3);
        run.tree("s2");
        let path = run.settle();
        assert_eq!(
            path,
            vec![gate.0, "verify", "review", "spec_check", "done"],
            "{}",
            g.id
        );
    }
}

#[test]
fn done_with_fresh_gates_but_no_integrity_receipt_still_blocks_on_integrity() {
    for (g, gate) in gated() {
        let mut run = Run::reviewing(&g, Some(gate), 3);
        run.approvals("s1");
        run.enter("spec_check", "spec_check");
        run.enter("done", "done");
        assert_eq!(
            run.decision(),
            Decision::Blocked(Blocked::DoneUnmet {
                missing: vec!["integrity".into()]
            }),
            "{}",
            g.id
        );
    }
}

#[test]
fn later_broken_probe_at_same_sha_invalidates_earlier_positive_probe() {
    let bf = graph::builtin("bugfix", 1).unwrap();
    let mut run = Run::reviewing(&bf, Some(("test_first", "test_first")), 3);
    assert!(run.state.has_fresh_test_first("s1"));
    run.push(
        "evidence.test_first",
        json!({"task": "t1", "node_invocation": "i1", "kind": "new", "test_ids": ["t"],
               "closure_digest": "d", "baseline": {"sha": "b0", "result": "absent"},
               "red": null, "green": {"sha": "s1", "verify_seq": 99}}),
    );
    assert!(!run.state.has_fresh_test_first("s1"));
    let edge = run.take();
    assert_eq!(edge.to_path, "test_first");

    let rf = graph::builtin("refactor", 1).unwrap();
    let mut run = Run::reviewing(&rf, Some(("contract", "contract")), 3);
    assert!(run.state.has_fresh_contract("s1"));
    run.push(
        "evidence.contract",
        json!({"task": "t1", "node_invocation": "i1", "closure_digest": "d",
               "base": {"sha": "b0", "verify_seq": 1}, "head": {"sha": "s1", "verify_seq": 99},
               "base_cases": 2, "cases_lost": 1, "broken": ["cases_lost"]}),
    );
    assert!(!run.state.has_fresh_contract("s1"));
    let edge = run.take();
    assert_eq!(edge.to_path, "contract");
}

#[test]
fn orchestrate_mode_verify_run_stale_reentry_uses_plan_collector() {
    let orch = graph::orchestrate_stage1();
    let exp = graph::expand(&orch);
    assert_eq!(exp.fresh_reentry_node(), Some("verify_run".into()));
    let mut run = Run::start(&orch, 3);
    run.tree("s1");
    run.enter("verify_run", "verify");
    run.verify("s1");
    assert_eq!(run.take().to_path, "review_run");
    run.enter("review_run", "review");
    run.approvals("s1");
    run.integrity("s1");
    assert_eq!(run.take().to_path, "spec_check");
    run.enter("spec_check", "spec_check");
    assert_eq!(run.take().to_path, "done");
    run.enter("done", "done");
    run.tree("s2");
    let edge = run.take();
    assert_eq!(edge.to_path, "verify_run");
    assert_eq!(edge.collector, Some("plan".into()));
    assert_eq!(edge.class, graph::Class::Rework);
}

#[test]
fn figure_out_done_report_stale_routes_to_findings() {
    let fo = graph::figure_out_stage1();
    let mut run = Run::start(&fo, 3);
    run.tree("s1");
    let f_inv = run.enter("findings", "findings");
    run.push(
        "evidence.findings",
        json!({"node_invocation": f_inv, "sha": "s1", "blob_oid": "b",
               "bytes": 10, "sha256": "d", "outside_paths": 0, "unbound": []}),
    );
    let to_decide = run.take();
    assert_eq!(to_decide.to_path, "decide");
    run.push(
        "approval.findings",
        json!({"decision": "approve", "node_invocation": to_decide.to_invocation, "display_sha256": "d",
               "authorized_by": {"kind": "human", "channel": "chat"},
               "recorded_by": {"kind": "agent"}}),
    );
    let to_done = run.take();
    assert_eq!(to_done.to_path, "done");
    run.tree("s2");
    let edge = run.take();
    assert_eq!(edge.to_path, "findings");
    assert_eq!(edge.class, graph::Class::Rework);
}

#[test]
fn replay_verdict_reproduced_on_ledger_containing_review_stale() {
    const R_ID: &str = "0192f3a4-5b6c-7000-8000-000000000001";
    let bf = graph::builtin("bugfix", 1).unwrap();
    let exp = graph::expand(&bf);

    struct Runner {
        state: State,
        seq: Seq,
        records: Vec<serde_json::Map<String, Value>>,
    }

    impl Runner {
        fn push(&mut self, kind: &str, payload: Value) {
            self.seq += 1;
            let p = parse_payload(kind, payload.clone()).unwrap();
            let record = Record {
                seq: self.seq,
                ts: "t".into(),
                kind: kind.into(),
                task: None,
                attempt: None,
                actor: controller(),
                payload: p,
                hash: String::new(),
            };
            self.state.apply(&record);
            let m = json!({"ts": "t", "type": kind, "run": R_ID, "schema": 1,
                           "actor": {"kind": "controller"}, "payload": payload})
            .as_object()
            .unwrap()
            .clone();
            self.records.push(m);
        }

        fn drive_edge(&mut self) {
            let Effect::Edge { edge, .. } = self.state.next_step().effect else {
                panic!("expected edge");
            };
            let p = crate::next::edge_payload(&edge, "x");
            self.push("edge.taken", p);
        }
    }

    let mut runner = Runner {
        state: State::default(),
        seq: 0,
        records: Vec::new(),
    };

    runner.push(
        "run.created",
        json!({"kit_version": "x", "render_format": "r", "pricing_digest": "d",
               "prompt_protocol_digest": "d", "providers": [],
               "host_compat": {"host": "claude", "registered": true, "roles": []},
               "enforcement": "none", "integration_base_oid": "b0", "cost": {"coverage": "c"},
               "security_digest": "S"}),
    );
    runner.push(
        "policy.pinned",
        json!({"max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3,
               "max_plan_submissions": 5, "max_revisions": 3, "max_revision_acks": 2,
               "max_node_invocations": null, "provider_retry": {"max": 3, "backoff_s": [1]},
               "verify": {"rerun_on_fail": 0}, "changed_paths_max": 10}),
    );
    runner.push(
        "bundle.pinned",
        json!({"graph": {"id": bf.id, "version": bf.version, "digest_source": "d",
                         "digest_expanded": exp.digest(),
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
    );
    runner.push(
        "spec.baselined",
        json!({"rev": 1, "cause": "initial", "artifact_path": "s", "artifact_digest": "d", "items": []}),
    );
    runner.push(
        "plan.validated",
        json!({"rev": 1, "cause": "initial", "spec_rev": 1, "tasks": [{"task_id": "t1", "def_digest": "d1"}]}),
    );
    runner.push(
        "evidence.tree",
        json!({"sha": "s1", "clean": true, "diff": {"base_oid": "b0", "target_oid": "s1"},
               "changed_paths": ["src/x"], "changed_paths_digest": "d",
               "changed_paths_truncated": false, "tree_hash": "Ts1"}),
    );
    runner.push(
        "node.entered",
        json!({"invocation": "i1", "path": "test_first", "kind": "test_first", "scope": "run", "cause": "start", "inputs": {}}),
    );
    runner.push(
        "evidence.test_first",
        json!({"task": "t1", "node_invocation": "i1", "kind": "new", "test_ids": ["t"],
               "closure_digest": "d", "baseline": {"sha": "b0", "result": "absent"},
               "red": {"sha": "r", "closure_blobs": {}},
               "green": {"sha": "s1", "verify_seq": 1}}),
    );

    runner.drive_edge();
    runner.push(
        "evidence.verify",
        json!({"sha": "s1", "tree_hash": "Ts1", "result": "green", "stack_id": "default", "flaky": false}),
    );
    runner.drive_edge();
    runner.push(
        "evidence.tree",
        json!({"sha": "s2", "clean": true, "diff": {"base_oid": "b0", "target_oid": "s2"},
               "changed_paths": ["src/x"], "changed_paths_digest": "d",
               "changed_paths_truncated": false, "tree_hash": "Ts2"}),
    );
    runner.drive_edge();

    let mut bytes = crate::ledger::seal_genesis(R_ID, runner.records[0].clone()).unwrap();
    for r in &runner.records[1..] {
        let line = crate::ledger::seal_next(&bytes, R_ID, r.clone()).unwrap();
        bytes.extend_from_slice(&line);
    }

    let report = crate::replay::replay(&bytes, R_ID, "x");
    assert_eq!(
        report.verdict,
        crate::replay::Verdict::Reproduced,
        "edges={:#?}",
        report.edges
    );
    let stale_edge = report
        .edges
        .iter()
        .find(|e| e.recorded.key == "stale")
        .unwrap();
    assert!(stale_edge.matches);
    assert_eq!(stale_edge.recorded.collector, None);
    assert_eq!(stale_edge.recorded.round, None);
}
