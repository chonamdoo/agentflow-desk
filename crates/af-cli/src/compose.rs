//! Loading a composition for `start` and `decl check composition`
//! (design §10.4·§10.5, V19; §20.2 PR 11; ADR-0007 `afdesk/5`).
//!
//! The YAML goes through the strict declaration loader (#300), then the
//! graph model ([`af_core::graph::from_value`], V01·V02), the loader's
//! expansion and the stage-1 validator (V03–V10·V12·V14·V20·V21). Built-in
//! runs pin only the kit data (V19); `afdesk/5` custom compositions pin
//! their validated canonical definition in `bundle.pinned.graph.definition`.

use std::path::{Component, Path, PathBuf};

use af_core::graph::{self, Expanded, Finding};
use af_core::policy::Limits;
use af_decl::schema::Cx;
use af_decl::yaml;
use serde_json::{Value, json};

pub const MAX_CUSTOM_COMPOSITION_BYTES: usize = 256 * 1024;
const MAX_CUSTOM_PROMPT_BYTES: usize = 1024 * 1024;

/// A loaded, validated composition.
pub struct Loaded {
    pub expanded: Expanded,
    /// `(prompt_ref, bytes)` of every node prompt, from the kit assets or custom composition.
    pub prompts: Vec<(String, Vec<u8>)>,
}

/// Validation failure when loading a custom v2 YAML composition (`afdesk/5`).
#[derive(Debug)]
pub struct CustomLoadError {
    pub message: String,
    pub findings: Vec<Finding>,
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
            prompts.push((reference.to_owned(), body.to_vec()));
        }
    }
    Ok(Loaded { expanded, prompts })
}

fn safe_relative_prompt_path(reference: &str) -> Option<PathBuf> {
    if !graph::is_safe_custom_prompt_ref(reference) {
        return None;
    }
    let mut out = PathBuf::new();
    for comp in Path::new(reference).components() {
        let Component::Normal(part) = comp else {
            return None;
        };
        out.push(part);
    }
    (!out.as_os_str().is_empty()).then_some(out)
}

fn resolve_custom_prompt(
    reference: &str,
    label: &str,
    leader: &Path,
    comp_dir_rel: &Path,
) -> Result<Vec<u8>, CustomLoadError> {
    let err = |message: String| CustomLoadError {
        message,
        findings: Vec::new(),
    };
    let Some(rel) = safe_relative_prompt_path(reference) else {
        return Err(err(format!(
            "{label}: prompt_ref {reference:?} must be a safe non-reserved relative path"
        )));
    };
    let mut candidates = Vec::new();
    let hidden = rel
        .iter()
        .any(|part| part.as_encoded_bytes().starts_with(b"."));
    if !comp_dir_rel.as_os_str().is_empty() || !hidden {
        candidates.push(comp_dir_rel.join(&rel));
    }
    let default_dir = Path::new(".agent-flow/compositions").join(&rel);
    if !candidates.contains(&default_dir) {
        candidates.push(default_dir);
    }
    let mut loaded: Option<Vec<u8>> = None;
    for candidate in &candidates {
        match crate::decl::read_optional_under_capped(leader, candidate, MAX_CUSTOM_PROMPT_BYTES) {
            Ok(Some(source)) => {
                loaded = Some(source.bytes);
                break;
            }
            Ok(None) => {}
            Err(e) => return Err(err(format!("{label}: prompt_ref {reference:?}: {e}"))),
        }
    }
    if loaded.is_none() && reference.starts_with("prompts/") {
        let embedded = format!("compositions/core-stage1/{reference}");
        if let Some(body) = af_install::asset_bytes(&embedded) {
            loaded = Some(body.to_vec());
        }
    }
    let Some(body) = loaded else {
        return Err(err(format!(
            "{label}: prompt_ref {reference:?} not found under composition directory or kit prompts"
        )));
    };
    if body.len() > MAX_CUSTOM_PROMPT_BYTES {
        return Err(err(format!(
            "{label}: prompt_ref {reference:?} exceeds {} bytes",
            MAX_CUSTOM_PROMPT_BYTES
        )));
    }
    if let Some(problem) = crate::skillset::text_problem(&body) {
        return Err(err(format!(
            "{label}: prompt_ref {reference:?} is not plain UTF-8 text: {problem}"
        )));
    }
    Ok(body)
}

fn secret_finding_in_value(value: &Value) -> Option<String> {
    let mut strings = Vec::new();
    af_core::secret::walk_json_strings("composition", value, &mut strings);
    strings
        .into_iter()
        .find(|(_, text)| af_core::secret::secret_shaped(text).is_some())
        .map(|(path, _)| path)
}

/// Parse and statically validate a custom v2 YAML 1.2 composition (`afdesk/5`)
/// without reading prompt files from disk. Rejects secret-shaped declaration
/// strings/keys without echoing values, unsupported fields, built-in ID
/// collisions, and all `V01`–`V18`/`V20`–`V21` violations.
pub fn check_custom(
    bytes: &[u8],
    label: &str,
    limits: Option<&Limits>,
) -> Result<Expanded, CustomLoadError> {
    if bytes.len() > MAX_CUSTOM_COMPOSITION_BYTES {
        return Err(CustomLoadError {
            message: format!(
                "{label}: exceeds maximum size of {} bytes",
                MAX_CUSTOM_COMPOSITION_BYTES
            ),
            findings: Vec::new(),
        });
    }
    let mut cx = Cx::new();
    let src = cx.add(label);
    let node = yaml::load(bytes, label, src).map_err(|e| CustomLoadError {
        message: if af_core::secret::secret_shaped(&e.to_string()).is_some() {
            format!("{label}: YAML parse error (details withheld: secret-shaped content)")
        } else {
            e.to_string()
        },
        findings: Vec::new(),
    })?;
    let json_val = node.to_json();
    if let Some(field) = secret_finding_in_value(&json_val) {
        return Err(CustomLoadError {
            message: format!(
                "{label}: {field} is secret-shaped (value not shown); a composition never carries a credential"
            ),
            findings: Vec::new(),
        });
    }
    let mut top_findings = graph::check_custom_top_keys(&json_val);
    let g = match graph::from_value(&json_val) {
        Ok(g) => g,
        Err(mut findings) => {
            top_findings.append(&mut findings);
            let codes: Vec<&str> = top_findings.iter().map(|f| f.code.as_str()).collect();
            return Err(CustomLoadError {
                message: format!(
                    "{label} failed static validation ({}): {}",
                    codes.join(", "),
                    top_findings[0].message
                ),
                findings: top_findings,
            });
        }
    };
    let expanded = graph::expand(&g);
    let mut findings = top_findings;
    findings.extend(graph::validate_custom(&expanded, limits));
    if !findings.is_empty() {
        let codes: Vec<&str> = findings.iter().map(|f| f.code.as_str()).collect();
        return Err(CustomLoadError {
            message: format!(
                "{label} failed static validation ({}): {}",
                codes.join(", "),
                findings[0].message
            ),
            findings,
        });
    }
    Ok(expanded)
}

fn is_kit_graph(exp: &Expanded) -> bool {
    let (id, version) = (exp.graph.id.as_str(), exp.graph.version);
    graph::builtin(id, version)
        .or_else(|| graph::builtin_subgraph(id, version))
        .is_some_and(|g| graph::expand(&g) == *exp)
}

pub fn check_declared(
    bytes: &[u8],
    label: &str,
    limits: Option<&Limits>,
) -> Result<(Expanded, Vec<Finding>), String> {
    let checked = check(bytes, label, limits);
    if let Ok((exp, _)) = &checked
        && is_kit_graph(exp)
    {
        return checked;
    }
    match check_custom(bytes, label, limits) {
        Ok(exp) => Ok((exp, Vec::new())),
        Err(e) if e.findings.is_empty() => Err(e.message),
        Err(e) => match checked {
            Ok((exp, _)) => Ok((exp, e.findings)),
            Err(_) => Err(e.message),
        },
    }
}

/// Resolve and validate prompt files for an already-validated custom composition.
pub fn load_custom_prompts(
    expanded: Expanded,
    label: &str,
    leader: &Path,
    comp_dir_rel: &Path,
) -> Result<Loaded, CustomLoadError> {
    let mut prompts: Vec<(String, Vec<u8>)> = Vec::new();
    let nodes = expanded
        .graph
        .nodes
        .iter()
        .chain(expanded.subgraphs.iter().flat_map(|s| s.graph.nodes.iter()));
    for node in nodes {
        let Some(reference) = node.param_str("prompt_ref") else {
            continue;
        };
        if prompts.iter().any(|(existing, _)| existing == reference) {
            continue;
        }
        let body = resolve_custom_prompt(reference, label, leader, comp_dir_rel)?;
        prompts.push((reference.to_owned(), body));
    }
    Ok(Loaded { expanded, prompts })
}

/// Load and statically validate a custom v2 YAML 1.2 composition (`afdesk/5`).
/// Enforces `V01`–`V18` and `V20`–`V21` (`V07`, `V12`, `V14`, `V21`) while relaxing only `V19`.
pub fn load_custom(
    bytes: &[u8],
    label: &str,
    leader: &Path,
    comp_dir_rel: &Path,
    limits: &Limits,
) -> Result<Loaded, CustomLoadError> {
    let expanded = check_custom(bytes, label, Some(limits))?;
    load_custom_prompts(expanded, label, leader, comp_dir_rel)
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

    #[test]
    fn load_custom_validates_v2_yaml_and_rejects_v07_v12_v14_v21() {
        let root = std::env::temp_dir().join(format!("af-compose-custom-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let comp_dir = root.join(".agent-flow").join("compositions");
        std::fs::create_dir_all(comp_dir.join("prompts")).unwrap();
        std::fs::write(comp_dir.join("prompts/design.md"), "# Design phase\n").unwrap();
        let limits = af_decl::policy::kit_defaults();

        let valid = r#"id: two-phase
version: 1
kind: graph
entry: spec
nodes:
  spec:       {kind: spec, phase: spec_pending}
  plan:       {kind: plan, phase: planned, max_tasks: 1, collector: true, rounds_max: policy.max_plan_revs}
  design:     {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/design.md}
  work:       {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  verify:     {kind: verify, phase: verifying, scope: run}
  review:     {kind: review, phase: verifying, scope: run, min_approvals: 2}
  spec_check: {kind: spec_check, phase: verifying}
  done:       {kind: done, disposition: pr}
routes:
  spec:       {baselined: plan}
  plan:       {validated: design}
  design:     {exited: work}
  work:       {exited: verify}
  verify:     {green: review, fail: work, error: '@blocked'}
  review:     {approve: spec_check, request-changes: work}
  spec_check: {met: done, unmet: plan}
"#;
        let loaded = load_custom(
            valid.as_bytes(),
            ".agent-flow/compositions/two-phase.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .expect("valid custom v2 composition loads");
        assert_eq!(loaded.expanded.graph.id, "two-phase");
        assert_eq!(loaded.prompts.len(), 2);
        assert!(
            loaded
                .prompts
                .iter()
                .any(|(r, b)| r == "prompts/design.md" && b == b"# Design phase\n")
        );
        assert!(loaded.prompts.iter().any(|(r, _)| r == "prompts/work.md"));

        let fwd_cycle = valid.replace(
            "review:     {approve: spec_check, request-changes: work}",
            "review:     {approve: work, request-changes: work}",
        );
        let err = load_custom(
            fwd_cycle.as_bytes(),
            "cycle.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("V07 forward cycle must fail");
        assert!(
            err.findings.iter().any(|f| f.code == "V07"),
            "{:?}",
            err.findings
        );

        let ci_watch = valid.replace(
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n  watch:      {kind: ci_watch, phase: verifying}\n",
        );
        let err = load_custom(
            ci_watch.as_bytes(),
            "ci.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("V12 ci_watch must fail");
        assert!(
            err.findings.iter().any(|f| f.code == "V12"),
            "{:?}",
            err.findings
        );

        let bad_rounds = valid.replace("rounds_max: 2", "rounds_max: 11");
        let err = load_custom(
            bad_rounds.as_bytes(),
            "rounds.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("V14 rounds_max > 10 must fail");
        assert!(
            err.findings.iter().any(|f| f.code == "V14"),
            "{:?}",
            err.findings
        );

        let reserved = valid.replace("prompts/design.md", crate::judge_rules::RESERVED_KEY);
        let err = load_custom(
            reserved.as_bytes(),
            "reserved.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("V21 reserved prompt_ref must fail");
        assert!(
            err.findings.iter().any(|f| f.code == "V21"),
            "{:?}",
            err.findings
        );

        let traversal = valid.replace("prompts/design.md", "../outside.md");
        assert!(
            load_custom(
                traversal.as_bytes(),
                "traversal.yaml",
                &root,
                Path::new(".agent-flow/compositions"),
                &limits,
            )
            .is_err()
        );

        let builtin_spoof = valid.replace("id: two-phase", "id: core-stage1");
        let err = load_custom(
            builtin_spoof.as_bytes(),
            "spoof.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("built-in ID spoof must fail");
        assert!(err.findings.iter().any(|f| f.code == "V01"), "{err:?}");

        let fake_secret = format!(
            "{}{}{}",
            "sk-ant-", "api03-", "AAAAAAAAAAAAAAAAAAAAAAAAAAAA"
        );
        let secret_yaml = valid.replace("phase: executing", &format!("phase: {fake_secret}"));
        let err = load_custom(
            secret_yaml.as_bytes(),
            "secret.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("secret-shaped phase must fail");
        assert!(!err.message.contains(&fake_secret), "{err:?}");

        for colliding in [
            "composition.yaml",
            "Composition.yaml",
            "skills/foo.md",
            "profile-default.json",
        ] {
            let bad = valid.replace("prompts/design.md", colliding);
            assert!(
                load_custom(
                    bad.as_bytes(),
                    "collide.yaml",
                    &root,
                    Path::new(".agent-flow/compositions"),
                    &limits,
                )
                .is_err(),
                "{colliding} must be rejected"
            );
        }

        let with_requires_profile = format!("requires_profile: {{gates: [test]}}\n{valid}");
        assert!(
            load_custom(
                with_requires_profile.as_bytes(),
                "req-prof.yaml",
                &root,
                Path::new(".agent-flow/compositions"),
                &limits,
            )
            .is_err()
        );

        let with_node_skills = valid.replace(
            "prompt_ref: prompts/design.md}",
            "prompt_ref: prompts/design.md, skills: [foo]}",
        );
        assert!(
            load_custom(
                with_node_skills.as_bytes(),
                "skills.yaml",
                &root,
                Path::new(".agent-flow/compositions"),
                &limits,
            )
            .is_err()
        );

        let with_node_requires = valid.replace(
            "prompt_ref: prompts/design.md}",
            "prompt_ref: prompts/design.md, requires: []}",
        );
        assert!(
            load_custom(
                with_node_requires.as_bytes(),
                "requires.yaml",
                &root,
                Path::new(".agent-flow/compositions"),
                &limits,
            )
            .is_err()
        );

        let mut high_limits = limits.clone();
        high_limits.review_rounds_max = 11;
        let policy_rounds = valid.replace("rounds_max: 2", "rounds_max: policy.review_rounds_max");
        let err = load_custom(
            policy_rounds.as_bytes(),
            "policy-rounds.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &high_limits,
        )
        .err()
        .expect("policy rounds_max > 10 must fail V14");
        assert!(err.findings.iter().any(|f| f.code == "V14"), "{err:?}");

        let verify_err_rework = valid.replace(
            "verify:     {green: review, fail: work, error: '@blocked'}",
            "verify:     {green: review, fail: work, error: work}",
        );
        let err = load_custom(
            verify_err_rework.as_bytes(),
            "verify-err.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("verify.error -> work must fail");
        assert!(err.findings.iter().any(|f| f.code == "V10"), "{err:?}");

        let two_specs = valid
            .replace(
                "  spec:       {kind: spec, phase: spec_pending}\n",
                "  spec:       {kind: spec, phase: spec_pending}\n  spec2:      {kind: spec, phase: spec_pending}\n",
            )
            .replace("spec:       {baselined: plan}", "spec:       {baselined: spec2}\n  spec2:      {baselined: plan}");
        let err = load_custom(
            two_specs.as_bytes(),
            "two-specs.yaml",
            &root,
            Path::new(".agent-flow/compositions"),
            &limits,
        )
        .err()
        .expect("V21 two spec nodes must fail");
        assert!(err.findings.iter().any(|f| f.code == "V21"), "{err:?}");

        let _ = std::fs::remove_dir_all(&root);
    }

    fn renamed_core_stage1() -> String {
        String::from_utf8_lossy(
            af_install::asset_bytes("compositions/core-stage1/1.yaml").expect("embedded"),
        )
        .replacen("id: core-stage1", "id: my-flow", 1)
    }

    #[test]
    fn decl_check_and_start_give_one_verdict_on_a_custom_composition() {
        let limits = af_decl::policy::kit_defaults();
        let valid = renamed_core_stage1();
        let (exp, findings) =
            check_declared(valid.as_bytes(), "my-flow.yaml", Some(&limits)).expect("parses");
        assert!(findings.is_empty(), "{findings:?}");
        assert_eq!(exp.graph.id, "my-flow");

        for (from, to, code) in [
            ("error: '@blocked'", "error: work", "V10"),
            ("workspace: integration", "workspace: [task]", "V01"),
            ("prompt_ref: prompts/work.md", "prompt_ref: 7", "V01"),
            ("prompt_ref: prompts/work.md", "prompt_ref: ../x.md", "V01"),
            ("min_approvals: 2", "min_approvals: '1'", "V01"),
            ("kind: graph", "requires_profile: {}\nkind: graph", "V01"),
        ] {
            assert!(valid.contains(from), "{from}");
            let edited = valid.replacen(from, to, 1);
            let started = check_custom(edited.as_bytes(), "my-flow.yaml", Some(&limits))
                .expect_err("start refuses it");
            let (_, checked) = check_declared(edited.as_bytes(), "my-flow.yaml", Some(&limits))
                .expect("a finding, not a parse error");
            assert_eq!(checked, started.findings, "{to}");
            assert!(checked.iter().any(|f| f.code == code), "{to}: {checked:?}");
        }

        let changed_kit_graph = valid
            .replacen("id: my-flow", "id: core-stage1", 1)
            .replacen("min_approvals: 2", "min_approvals: 3", 1);
        let (_, findings) =
            check_declared(changed_kit_graph.as_bytes(), "x.yaml", Some(&limits)).expect("parses");
        assert!(
            findings.iter().any(|f| f.code == "V01" && f.path == "id"),
            "{findings:?}"
        );
    }

    #[test]
    fn decl_check_accepts_every_kit_graph_and_subgraph() {
        let limits = af_decl::policy::kit_defaults();
        for id in [
            "core-stage1",
            "bugfix",
            "refactor",
            "figure-out",
            "doc-stage1",
            "parallel",
            "orchestrate",
            "task-verify",
        ] {
            let bytes = [
                format!("compositions/{id}/1.yaml"),
                format!("compositions/opt-in/{id}/1.yaml"),
            ]
            .iter()
            .find_map(|path| af_install::asset_bytes(path))
            .expect("embedded");
            let (_, findings) = check_declared(bytes, id, Some(&limits)).expect("parses");
            assert!(findings.is_empty(), "{id}: {findings:?}");
        }
    }

    #[test]
    fn a_composition_at_the_repository_root_reads_its_neighbour_prompts() {
        let root = std::env::temp_dir().join(format!("af-compose-root-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("prompts")).unwrap();
        std::fs::create_dir_all(root.join(".private")).unwrap();
        std::fs::write(root.join("prompts/work.md"), "# My work\n").unwrap();
        std::fs::write(root.join(".private/work.md"), "# Hidden\n").unwrap();
        let limits = af_decl::policy::kit_defaults();
        let yaml = renamed_core_stage1();
        let loaded = load_custom(
            yaml.as_bytes(),
            "my-flow.yaml",
            &root,
            Path::new(""),
            &limits,
        )
        .expect("the root prompt is found");
        assert_eq!(
            loaded.prompts,
            [("prompts/work.md".to_owned(), b"# My work\n".to_vec())]
        );

        let hidden = yaml.replacen("prompts/work.md", ".private/work.md", 1);
        let err = load_custom(
            hidden.as_bytes(),
            "my-flow.yaml",
            &root,
            Path::new(""),
            &limits,
        )
        .err()
        .expect("a hidden directory of the repository root is not a prompt directory");
        assert!(err.message.contains("not found"), "{err:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn custom_report_yaml_passes_while_invalid_and_pr_findings_fail() {
        let limits = af_decl::policy::kit_defaults();
        let valid_report = r#"id: custom-doc-report
version: 1
kind: graph
entry: spec
nodes:
  spec:     {kind: spec, phase: spec_pending}
  draft:    {kind: agent_step, phase: executing, workspace: integration, prompt_ref: prompts/work.md, collector: true, rounds_max: 2}
  findings: {kind: findings, phase: verifying, doc_gates: true}
  decide:   {kind: approval, phase: deciding, display: findings, authorized_by_allowed: [human], ci: block}
  done:     {kind: done, disposition: report}
routes:
  spec:     {baselined: draft}
  draft:    {exited: findings}
  findings: {bound: decide, unbound: draft}
  decide:   {approve: done, reject: draft, skipped: '@blocked'}
"#;
        let exp = check_custom(
            valid_report.as_bytes(),
            "custom-doc-report.yaml",
            Some(&limits),
        )
        .expect("custom report YAML validates");
        assert!(graph::is_report_graph(&exp));

        let bad_doc_gates = valid_report.replace("doc_gates: true", "doc_gates: 'yes'");
        let err = check_custom(bad_doc_gates.as_bytes(), "bad.yaml", Some(&limits)).unwrap_err();
        assert!(
            err.findings
                .iter()
                .any(|f| f.code == "V11" && f.path == "nodes.findings.doc_gates"),
            "{err:?}"
        );

        let pr_with_findings = renamed_core_stage1().replace(
            "  spec_check: {kind: spec_check, phase: verifying}\n",
            "  spec_check: {kind: spec_check, phase: verifying}\n  findings:   {kind: findings, phase: verifying}\n",
        );
        let err = check_custom(
            pr_with_findings.as_bytes(),
            "pr-findings.yaml",
            Some(&limits),
        )
        .unwrap_err();
        assert!(
            err.findings
                .iter()
                .any(|f| f.code == "V12" && f.path == "nodes.findings"),
            "{err:?}"
        );
    }
}
