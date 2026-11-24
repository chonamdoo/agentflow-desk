#![cfg(test)]

use alloc::borrow::ToOwned;
use alloc::string::String;

use crate::graph::{self, Graph};
use crate::ledger::Record;
use crate::next::State;
use crate::record::parse_payload;
use crate::{Blocked, Decision, WaitOn};
use serde_json::{Value, json};

fn controller() -> crate::record::Actor {
    serde_json::from_value(json!({"kind": "controller"})).unwrap()
}

struct Harness {
    state: State,
    seq: u64,
}

impl Harness {
    fn start(graph: &Graph) -> Self {
        let mut h = Self {
            state: State::default(),
            seq: 0,
        };
        h.push(
            "run.created",
            json!({
                "kit_version": "x",
                "render_format": "r",
                "pricing_digest": "d",
                "prompt_protocol_digest": "d",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "b0",
                "cost": {"coverage": "c"},
                "security_digest": "S",
            }),
        );
        h.push(
            "policy.pinned",
            json!({
                "max_attempts": 3,
                "max_plan_revs": 2,
                "review_rounds_max": 2,
                "max_plan_submissions": 5,
                "max_revisions": 3,
                "max_revision_acks": 2,
                "max_node_invocations": null,
                "provider_retry": {"max": 3, "backoff_s": [1]},
                "verify": {"rerun_on_fail": 0},
                "changed_paths_max": 10,
            }),
        );
        h.push(
            "bundle.pinned",
            json!({
                "graph": {
                    "id": graph.id,
                    "version": graph.version,
                    "digest_source": "d",
                    "digest_expanded": graph::expand(graph).digest(),
                    "treatment_digest": "d",
                    "subgraphs": {},
                    "node_types": {},
                    "prompts": {},
                    "loader_format": "1",
                    "source": null,
                    "eval_status": "candidate",
                    "selected_by": "explicit",
                },
                "team": null,
                "skills": {},
                "skills_placements": {},
                "profile": {
                    "stacks": [{
                        "id": "default",
                        "profile": "p",
                        "digest": "d",
                        "root": ".",
                        "provision_root": ".",
                        "depends_on": [],
                        "gates_always": false,
                        "selected_by": "explicit",
                        "overrides_team": false,
                        "ignored_overrides": [],
                        "signals": [],
                    }],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d",
                    "stacks_declaration_digest": "d",
                    "effective_digest": "d",
                },
            }),
        );
        h
    }

    fn push(&mut self, kind: &str, payload: Value) {
        self.seq += 1;
        let payload = parse_payload(kind, payload).unwrap_or_else(|e| panic!("{kind}: {e}"));
        let record = Record {
            seq: self.seq,
            ts: "2026-11-24T00:00:00Z".into(),
            kind: kind.into(),
            task: None,
            attempt: None,
            actor: controller(),
            payload,
            hash: String::new(),
        };
        self.state.apply(&record);
    }

    fn enter(&mut self, inv: &str, path: &str, kind: &str) {
        self.push(
            "node.entered",
            json!({
                "invocation": inv,
                "path": path,
                "kind": kind,
                "scope": "run",
                "cause": "start",
                "inputs": {},
            }),
        );
    }

    fn clean_tree(&mut self, sha: &str) {
        self.push(
            "evidence.tree",
            json!({
                "sha": sha,
                "clean": true,
                "diff": {"base_oid": "b0", "target_oid": sha},
                "changed_paths": ["src/a.rs"],
                "changed_paths_digest": "d",
                "changed_paths_truncated": false,
            }),
        );
    }

    fn bundle_observed(&mut self, state: &str) {
        self.push(
            "bundle.observed",
            json!({
                "state": state,
                "digest": null,
            }),
        );
    }
}

fn bundle_blocked_cases() -> [(&'static str, Decision); 3] {
    [
        ("mismatch", Decision::Blocked(Blocked::BundleInvalid)),
        ("missing", Decision::Blocked(Blocked::BundleInvalid)),
        ("unreadable", Decision::Blocked(Blocked::Io)),
    ]
}

#[test]
fn test_first_job_respects_bundle_pause_and_terminal_blocks() {
    let g = graph::bugfix_stage1();
    let sha = "a".repeat(40);
    let mut base = Harness::start(&g);
    base.enter("i1", "test_first", "test_first");
    base.clean_tree(&sha);
    assert_eq!(
        base.state.decide(),
        Decision::Wait {
            on: WaitOn::NoHandler
        }
    );
    assert_eq!(
        base.state.test_first_job(),
        Some(("i1".to_owned(), sha.clone()))
    );

    for (obs, expected) in bundle_blocked_cases() {
        let mut h = Harness::start(&g);
        h.enter("i1", "test_first", "test_first");
        h.clean_tree(&sha);
        h.bundle_observed(obs);
        assert_eq!(h.state.decide(), expected);
        assert_eq!(h.state.test_first_job(), None);
    }

    let mut paused = Harness::start(&g);
    paused.enter("i1", "test_first", "test_first");
    paused.clean_tree(&sha);
    paused.push("run.paused", json!({"cause": "user"}));
    assert_eq!(paused.state.decide(), Decision::Pause);
    assert_eq!(paused.state.test_first_job(), None);

    let mut aborted = Harness::start(&g);
    aborted.enter("i1", "test_first", "test_first");
    aborted.clean_tree(&sha);
    aborted.push(
        "run.aborted",
        json!({"authorized_by": {"kind": "human", "channel": "chat"}, "recorded_by": {"kind": "controller"}}),
    );
    assert_eq!(
        aborted.state.decide(),
        Decision::Wait {
            on: WaitOn::RunAborted
        }
    );
    assert_eq!(aborted.state.test_first_job(), None);
}

#[test]
fn contract_job_respects_bundle_pause_and_terminal_blocks() {
    let g = graph::refactor_stage1();
    let sha = "b".repeat(40);
    let mut base = Harness::start(&g);
    base.enter("i1", "contract", "contract");
    base.clean_tree(&sha);
    assert_eq!(
        base.state.decide(),
        Decision::Wait {
            on: WaitOn::NoHandler
        }
    );
    assert_eq!(
        base.state.contract_job(),
        Some(("i1".to_owned(), sha.clone()))
    );

    for (obs, expected) in bundle_blocked_cases() {
        let mut h = Harness::start(&g);
        h.enter("i1", "contract", "contract");
        h.clean_tree(&sha);
        h.bundle_observed(obs);
        assert_eq!(h.state.decide(), expected);
        assert_eq!(h.state.contract_job(), None);
    }

    let mut paused = Harness::start(&g);
    paused.enter("i1", "contract", "contract");
    paused.clean_tree(&sha);
    paused.push("run.paused", json!({"cause": "user"}));
    assert_eq!(paused.state.decide(), Decision::Pause);
    assert_eq!(paused.state.contract_job(), None);
}

#[test]
fn findings_job_respects_bundle_pause_and_terminal_blocks() {
    let g = graph::figure_out_stage1();
    let mut base = Harness::start(&g);
    base.enter("i1", "findings", "findings");
    assert_eq!(
        base.state.decide(),
        Decision::Wait {
            on: WaitOn::NoHandler
        }
    );
    assert_eq!(base.state.findings_job(), Some("i1".to_owned()));

    for (obs, expected) in bundle_blocked_cases() {
        let mut h = Harness::start(&g);
        h.enter("i1", "findings", "findings");
        h.bundle_observed(obs);
        assert_eq!(h.state.decide(), expected);
        assert_eq!(h.state.findings_job(), None);
    }

    let mut paused = Harness::start(&g);
    paused.enter("i1", "findings", "findings");
    paused.push("run.paused", json!({"cause": "user"}));
    assert_eq!(paused.state.decide(), Decision::Pause);
    assert_eq!(paused.state.findings_job(), None);
}
