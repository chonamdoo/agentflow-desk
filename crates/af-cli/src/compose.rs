//! Loading a kit composition for `start` and `decl check composition`
//! (design §10.4·§10.5, V19; §20.2 PR 11).
//!
//! The YAML goes through the strict declaration loader (#300), then the
//! graph model ([`af_core::graph::from_value`], V01·V02), the loader's
//! expansion and the stage-1 validator (V03–V10·V12·V14·V20·V21). A
//! stage-1 bundle loads only a built-in graph, and the asset must be that
//! graph exactly (V19) — the interpreter runs the built-in data.

use af_core::graph::{self, Expanded, Finding};
use af_core::policy::Limits;
use af_decl::schema::Cx;
use af_decl::yaml;
use serde_json::{Value, json};

/// A loaded, validated composition.
pub struct Loaded {
    pub expanded: Expanded,
    /// `(prompt_ref, bytes)` of every node prompt, from the kit assets.
    pub prompts: Vec<(String, &'static [u8])>,
}

/// The findings of `bytes` as a composition (empty: valid). `limits` adds
/// V14's fuel check against a pinned policy.
pub fn check(
    bytes: &[u8],
    label: &str,
    limits: Option<&Limits>,
) -> Result<(Expanded, Vec<Finding>), String> {
    let mut cx = Cx::new();
    let src = cx.add(label);
    let node = yaml::load(bytes, label, src).map_err(|e| e.to_string())?;
    match graph::from_value(&node.to_json()) {
        Ok(g) => {
            let exp = graph::expand(&g);
            let mut findings = graph::validate(&exp, limits);
            for node in exp
                .graph
                .nodes
                .iter()
                .chain(exp.subgraphs.iter().flat_map(|s| s.graph.nodes.iter()))
            {
                if node.param_str("prompt_ref") == Some(crate::judge_rules::RESERVED_KEY) {
                    findings.push(Finding {
                        code: "V21".into(),
                        path: format!("nodes.{}.prompt_ref", node.name),
                        message: format!(
                            "prompt_ref '{}' is reserved for judge_rules",
                            crate::judge_rules::RESERVED_KEY
                        ),
                        cycle: None,
                        related: Vec::new(),
                    });
                }
            }
            Ok((exp, findings))
        }
        Err(findings) => Ok((
            graph::expand(&graph::Graph {
                id: String::new(),
                version: 0,
                kind: String::new(),
                entry: String::new(),
                nodes: Vec::new(),
                edges: Vec::new(),
            }),
            findings,
        )),
    }
}

/// The kit asset directory of a composition: `compositions/<id>`, or
/// `compositions/opt-in/<id>` for an opt-in candidate (not in the kit list or
/// the routing table; proposal parallel-fanout §8).
pub fn asset_dir(id: &str) -> String {
    if crate::start::OPT_IN.iter().any(|(i, _)| *i == id) {
        format!("compositions/opt-in/{id}")
    } else {
        format!("compositions/{id}")
    }
}

/// Load the kit composition `id@version` for a run (V19).
pub fn load(id: &str, version: u64, bytes: &[u8], limits: &Limits) -> Result<Loaded, String> {
    let label = format!("kit:compositions/{id}/{version}.yaml");
    let (expanded, findings) = check(bytes, &label, Some(limits))?;
    if !findings.is_empty() {
        return Err(format!(
            "{label} does not validate: {}",
            serde_json::to_string(&findings).unwrap_or_default()
        ));
    }
    let Some(builtin) = graph::builtin(id, version) else {
        return Err(format!(
            "{id}@{version} is not a graph this stage-1 kit runs (V19)"
        ));
    };
    if expanded != graph::expand(&builtin) {
        return Err(format!(
            "{label} is not the built-in {id}@{version} graph (V19)"
        ));
    }
    let mut prompts = Vec::new();
    // A kit subgraph's node prompts are its graph's (proposal parallel-fanout §3.6).
    let nodes = expanded
        .graph
        .nodes
        .iter()
        .chain(expanded.subgraphs.iter().flat_map(|s| s.graph.nodes.iter()));
    for node in nodes {
        if let Some(reference) = node.param_str("prompt_ref") {
            if reference == crate::judge_rules::RESERVED_KEY {
                return Err(format!(
                    "{label}: prompt_ref '{reference}' is reserved for judge_rules"
                ));
            }
            let path = format!("{}/{reference}", asset_dir(id));
            let Some(body) = af_install::asset_bytes(&path) else {
                return Err(format!("{label}: prompt {reference} is not embedded"));
            };
            prompts.push((reference.to_owned(), body));
        }
    }
    Ok(Loaded { expanded, prompts })
}

/// V25·V26 for the attach overlay: every attached node path names a node
/// of the expanded graph whose kind takes skills (`agent_step`, `plan`,
/// `review` — §10.5 V26: the plan decides the work's write_scope); a
/// `<path>:<angle>` target names a review node and an angle of `angles`
/// (the pinned profile's `review_angles` ∪ the kit generalist, R14 §2.3).
pub fn check_attach(
    exp: &Expanded,
    placements: &serde_json::Map<String, Value>,
    angles: &[String],
) -> Result<(), Finding> {
    for target in placements.keys() {
        let (path, angle) = match target.split_once(':') {
            Some((p, a)) => (p.to_owned(), Some(a)),
            None => (target.clone(), None),
        };
        if let Some(angle) = angle {
            let review = exp
                .node(&path)
                .is_some_and(|n| n.kind == graph::Kind::Review);
            if !review || !angles.iter().any(|a| a == angle) {
                return Err(Finding {
                    code: "V26".into(),
                    path: target.clone(),
                    message: format!(
                        "skills attach to `<review node>:<angle>` only for a review node and an angle of the pinned profile's review_angles or the kit generalist ({}); {target:?} is not one",
                        angles.join(", ")
                    ),
                    cycle: None,
                    related: Vec::new(),
                });
            }
            continue;
        }
        let path = &path;
        match exp.node(path) {
            None => {
                return Err(Finding {
                    code: "V25".into(),
                    path: path.clone(),
                    message: format!(
                        "skills are attached to {path:?}, which is not a node of {}@{}",
                        exp.graph.id, exp.graph.version
                    ),
                    cycle: None,
                    related: Vec::new(),
                });
            }
            Some(node)
                if !matches!(
                    node.kind,
                    graph::Kind::AgentStep | graph::Kind::Plan | graph::Kind::Review
                ) =>
            {
                return Err(Finding {
                    code: "V26".into(),
                    path: path.clone(),
                    message: format!(
                        "skills attach to agent_step, plan or review nodes; {path} is {}",
                        node.kind.name()
                    ),
                    cycle: None,
                    related: Vec::new(),
                });
            }
            Some(_) => {}
        }
    }
    Ok(())
}

/// The `decl check composition` report fields.
pub fn report(exp: &Expanded, findings: &[Finding], limits: Option<&Limits>) -> Value {
    let mut out = json!({
        "ok": findings.is_empty(),
        "errors": findings,
    });
    if findings.is_empty() {
        out["digest_expanded"] = json!(exp.digest());
        out["expanded"] = exp.to_value();
        if let Some(l) = limits {
            out["fuel_bound"] = json!(exp.fuel_bound(l));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shipped_bugfix_asset_is_the_builtin_graph_and_validates() {
        let bytes = af_install::asset_bytes("compositions/bugfix/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let loaded = load("bugfix", 1, bytes, &limits).expect("loads");
        let builtin = graph::builtin("bugfix", 1).expect("built in");
        assert_eq!(loaded.expanded, graph::expand(&builtin));
        // A bug-fix graph that skips the gate (work exits to verify) is not
        // the built-in graph: V19 refuses it.
        let skipped = String::from_utf8_lossy(bytes).replace(
            "work:       {exited: test_first}",
            "work:       {exited: verify}",
        );
        assert!(load("bugfix", 1, skipped.as_bytes(), &limits).is_err());
    }

    #[test]
    fn the_shipped_refactor_asset_is_the_builtin_graph_and_validates() {
        let bytes = af_install::asset_bytes("compositions/refactor/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let loaded = load("refactor", 1, bytes, &limits).expect("loads");
        let builtin = graph::builtin("refactor", 1).expect("built in");
        assert_eq!(loaded.expanded, graph::expand(&builtin));
        assert!(graph::validate(&loaded.expanded, Some(&limits)).is_empty());
        // A refactor graph that skips the gate (work exits to verify), routes
        // a broken contract forward, or sends a red base back to work instead
        // of blocking, is not the built-in graph: V19 refuses it.
        let text = String::from_utf8_lossy(bytes);
        for (from, to) in [
            (
                "work:       {exited: contract}",
                "work:       {exited: verify}",
            ),
            (
                "contract:   {held: verify, broken: work, base_red: '@blocked'}",
                "contract:   {held: verify, broken: verify, base_red: '@blocked'}",
            ),
            (
                "contract:   {held: verify, broken: work, base_red: '@blocked'}",
                "contract:   {held: verify, broken: work, base_red: work}",
            ),
        ] {
            assert!(text.contains(from), "{from}");
            let changed = text.replace(from, to);
            assert!(
                load("refactor", 1, changed.as_bytes(), &limits).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn the_shipped_figure_out_asset_is_the_builtin_graph_and_validates() {
        let bytes = af_install::asset_bytes("compositions/figure-out/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let loaded = load("figure-out", 1, bytes, &limits).expect("loads");
        let builtin = graph::builtin("figure-out", 1).expect("built in");
        assert_eq!(loaded.expanded, graph::expand(&builtin));
        assert_eq!(loaded.prompts.len(), 1);
        assert_eq!(loaded.prompts[0].0, "prompts/explore.md");
        // A figure-out graph that skips the report check (explore exits to
        // decide), routes an unbound report forward, sends a reject on to
        // done, or lets CI skip the person is not the built-in graph: V19
        // (and the validator) refuse it.
        let text = String::from_utf8_lossy(bytes);
        for (from, to) in [
            ("explore:  {exited: findings}", "explore:  {exited: decide}"),
            (
                "findings: {bound: decide, unbound: explore}",
                "findings: {bound: decide, unbound: decide}",
            ),
            (
                "decide:   {approve: done, reject: explore, skipped: '@blocked'}",
                "decide:   {approve: done, reject: done, skipped: '@blocked'}",
            ),
            ("ci: block", "ci: skip"),
        ] {
            assert!(text.contains(from), "{from}");
            let changed = text.replace(from, to);
            assert!(
                load("figure-out", 1, changed.as_bytes(), &limits).is_err(),
                "{to}"
            );
        }
    }

    #[test]
    fn the_shipped_opt_in_parallel_assets_are_the_builtin_graph_and_subgraph() {
        let limits = af_decl::policy::kit_defaults();
        let bytes =
            af_install::asset_bytes("compositions/opt-in/parallel/1.yaml").expect("embedded");
        let loaded = load("parallel", 1, bytes, &limits).expect("loads");
        assert_eq!(loaded.expanded, graph::expand(&graph::parallel_stage1()));
        assert_eq!(
            loaded
                .prompts
                .iter()
                .map(|(r, _)| r.as_str())
                .collect::<Vec<_>>(),
            ["prompts/task.md"]
        );
        let sub =
            af_install::asset_bytes("compositions/opt-in/task-verify/1.yaml").expect("embedded");
        let (exp, findings) = check(sub, "task-verify", None).expect("parses");
        assert!(findings.is_empty(), "{findings:?}");
        assert_eq!(exp, graph::expand(&graph::task_verify_subgraph()));
        // Not a kit composition (no routing entry, never listed).
        assert!(!crate::start::kit_compositions().contains_key("parallel"));
    }

    #[test]
    fn the_shipped_opt_in_orchestrate_asset_is_the_builtin_graph() {
        let limits = af_decl::policy::kit_defaults();
        let bytes =
            af_install::asset_bytes("compositions/opt-in/orchestrate/1.yaml").expect("embedded");
        let loaded = load("orchestrate", 1, bytes, &limits).expect("loads");
        assert_eq!(loaded.expanded, graph::expand(&graph::orchestrate_stage1()));
        let mut refs: Vec<&str> = loaded.prompts.iter().map(|(r, _)| r.as_str()).collect();
        refs.sort_unstable();
        assert_eq!(refs, ["prompts/orchestrate-survey.md", "prompts/task.md"]);
        // Not a kit composition (no routing entry, never listed).
        assert!(!crate::start::kit_compositions().contains_key("orchestrate"));
        assert!(crate::start::opt_in("orchestrate", 1));
    }

    #[test]
    fn the_shipped_core_stage1_asset_is_the_builtin_graph() {
        let bytes = af_install::asset_bytes("compositions/core-stage1/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let loaded = load("core-stage1", 1, bytes, &limits).expect("loads");
        let builtin = graph::builtin("core-stage1", 1).expect("built in");
        assert_eq!(loaded.expanded, graph::expand(&builtin));
        assert_eq!(loaded.prompts.len(), 1);
        assert_eq!(loaded.expanded.fuel_bound(&limits), 110);
    }

    /// §33.3 (2026-10-28): kit prompt assets are render inputs too — plain
    /// UTF-8 text, so the render never needs a lossy conversion.
    #[test]
    fn the_shipped_node_prompts_are_plain_utf8_text() {
        let bytes = af_install::asset_bytes("compositions/core-stage1/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let loaded = load("core-stage1", 1, bytes, &limits).expect("loads");
        for (reference, body) in &loaded.prompts {
            assert_eq!(crate::skillset::text_problem(body), None, "{reference}");
        }
    }

    #[test]
    fn the_shipped_doc_stage1_asset_is_the_builtin_graph_and_validates() {
        let bytes =
            af_install::asset_bytes("compositions/opt-in/doc-stage1/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let loaded = load("doc-stage1", 1, bytes, &limits).expect("loads");
        let builtin = graph::builtin("doc-stage1", 1).expect("built in");
        assert_eq!(loaded.expanded, graph::expand(&builtin));
        assert_eq!(loaded.prompts.len(), 1);
        assert_eq!(loaded.prompts[0].0, "prompts/work.md");
        assert!(crate::start::opt_in("doc-stage1", 1));
        assert!(!crate::start::kit_compositions().contains_key("doc-stage1"));
        assert!(
            !loaded
                .expanded
                .graph
                .nodes
                .iter()
                .any(|n| n.kind == graph::Kind::TestFirst),
            "doc-stage1 must not coerce test_first"
        );
    }

    #[test]
    fn reserved_judge_rules_prompt_ref_is_rejected() {
        let bytes = af_install::asset_bytes("compositions/core-stage1/1.yaml").expect("embedded");
        let limits = af_decl::policy::kit_defaults();
        let text = String::from_utf8_lossy(bytes);
        assert!(text.contains("prompts/work.md"));
        let reserved = text.replace("prompts/work.md", crate::judge_rules::RESERVED_KEY);
        let (_, findings) = check(reserved.as_bytes(), "reserved", Some(&limits)).expect("parses");
        assert!(
            findings
                .iter()
                .any(|f| f.message.contains(crate::judge_rules::RESERVED_KEY)),
            "{findings:?}"
        );
    }
}
